//! A session's persistent Review, terminal, file, and browser tabs.

#[cfg(not(target_os = "linux"))]
use crate::view::component::browser::Browser;
use crate::{
    model::{
        project::Machine, settings::PanelTabs, watch::directory::Directory, workspace::Workspace,
    },
    view::{
        component::{
            changes::Changes,
            file::FileView,
            files::Files,
            terminal::{DirectoryChanged, Exited, Terminal},
        },
        kit::{layout, watch::FocusWatch},
        window::{
            chrome,
            root::{self, Cydonia, ToggleChanges},
        },
    },
};
use bezel::{
    gpui::{
        self, AnyElement, App, Axis, Context, DragMoveEvent, Empty, Entity, Focusable, Render,
        Subscription, WeakEntity, Window, div, prelude::*, px,
    },
    motion::{Fade, Painter},
    theme::{TextStyle, Theme, Typeset},
    ui::{
        context_menu::{ContextMenu, Place},
        icons,
        menu::Item,
        tabs,
        tooltip::{Tooltip, TooltipExt as _},
        widgets::{ButtonStyle, Buttons as _},
    },
};
use std::{collections::HashMap, path::PathBuf};
mod persistence;

/// Whether the right panel is up for a directory nothing was saved for.
const UNSAVED_PANEL_OPEN: bool = true;

gpui::actions!(
    session_panel,
    [
        OpenFile,
        NewTerminal,
        CloseTab,
        ToggleFiles,
        NextTab,
        PrevTab
    ]
);

struct FilesResize;

/// The launch view's link to the settings that switch its tabs back on.
pub struct OpenFeatures;

impl gpui::EventEmitter<OpenFeatures> for Panel {}

/// What the launch view and the `+` menu offer.
#[derive(Clone, Copy)]
enum Launch {
    Review,
    Terminal,
    #[cfg(not(target_os = "linux"))]
    Browser,
    Files,
}

impl Launch {
    /// `None` where the build carries no browser.
    fn browser() -> Option<Self> {
        #[cfg(not(target_os = "linux"))]
        return Some(Self::Browser);
        #[cfg(target_os = "linux")]
        None
    }

    fn label(self) -> &'static str {
        match self {
            Self::Review => "Review",
            Self::Terminal => "Terminal",
            #[cfg(not(target_os = "linux"))]
            Self::Browser => "Browser",
            Self::Files => "Files",
        }
    }

    fn icon(self) -> &'static [u8] {
        match self {
            Self::Review => icons::development::GitCompare,
            Self::Terminal => icons::development::Terminal,
            #[cfg(not(target_os = "linux"))]
            Self::Browser => icons::navigation::Globe,
            Self::Files => icons::files::Folder,
        }
    }
}

enum Content {
    Review(Entity<Changes>),
    Terminal(Entity<Terminal>),
    File(Entity<FileView>),
    #[cfg(not(target_os = "linux"))]
    Browser(Entity<Browser>),
}
struct Tab {
    content: Content,
    _subscriptions: Vec<Subscription>,
}

pub struct Panel {
    /// The machine `cwd` is on.
    pub(crate) machine: Machine,
    cwd: PathBuf,
    project_root: PathBuf,
    /// The watch on `project_root`, from when the files tree or the review is
    /// first shown.
    directory: Option<(Entity<Directory>, Subscription)>,
    files: Option<Entity<Files>>,
    files_open: bool,
    files_width: f32,
    files_subscription: Option<Subscription>,
    focus: gpui::FocusHandle,
    focus_watch: FocusWatch,
    /// The row: which tabs are open, in what order, and which is in front.
    strip: tabs::Strip<usize>,
    reorder: tabs::Reorder<usize>,
    /// What each of the strip's ids holds. Keyed rather than held in the strip
    /// so the order is arithmetic the strip can do without a window.
    contents: HashMap<usize, Tab>,
    next_id: usize,
    /// The `+` menu.
    menu: ContextMenu<Self>,
    closing: Option<usize>,
    focus_pending: bool,
    restore_pending: Option<persistence::SavedPanel>,
    /// Which switchable tabs may be open: the settings' word, pushed in by
    /// the root, within [`Self::offers`].
    tabs: PanelTabs,
    /// Which switchable tabs this panel holds at all, whatever the settings
    /// say.
    offers: PanelTabs,
    /// Whose settings the panel's files read.
    workspace: WeakEntity<Workspace>,
    /// Its tab row is the right end of the window's top row, and leaves room
    /// for the window's corner controls — see [`Cydonia::sync_edges`].
    pub(crate) on_top: bool,
}

impl Panel {
    pub fn new(cwd: PathBuf, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let focus = cx.focus_handle();
        let focus_watch = FocusWatch::new(&focus, window, cx);
        Self {
            machine: Machine::Local,
            project_root: cwd.clone(),
            directory: None,
            files: None,
            files_open: false,
            files_width: 220.,
            files_subscription: None,
            cwd,
            focus,
            focus_watch,
            strip: tabs::Strip::new(),
            reorder: tabs::Reorder::new(),
            contents: HashMap::new(),
            next_id: 0,
            menu: ContextMenu::default(),
            closing: None,
            focus_pending: false,
            restore_pending: None,
            tabs: PanelTabs::default(),
            offers: PanelTabs::default(),
            workspace: WeakEntity::new_invalid(),
            on_top: false,
        }
    }

    /// Take the settings' word on which tabs may be open, closing the ones
    /// that may not.
    pub(crate) fn set_tabs(&mut self, tabs: PanelTabs, cx: &mut Context<Self>) {
        let tabs = PanelTabs {
            review: tabs.review && self.offers.review,
            files: tabs.files && self.offers.files,
            browser: tabs.browser && self.offers.browser,
        };
        if self.tabs == tabs {
            return;
        }
        self.tabs = tabs;
        if !tabs.review {
            let reviews: Vec<usize> = self
                .ordered()
                .filter(|(_, tab)| matches!(tab.content, Content::Review(_)))
                .map(|(id, _)| id)
                .collect();
            for id in reviews {
                self.remove(id, cx);
            }
        }
        #[cfg(not(target_os = "linux"))]
        if !tabs.browser {
            let browsers: Vec<usize> = self
                .ordered()
                .filter(|(_, tab)| matches!(tab.content, Content::Browser(_)))
                .map(|(id, _)| id)
                .collect();
            for id in browsers {
                self.remove(id, cx);
            }
        }
        if !tabs.files {
            self.files_open = false;
        }
        cx.notify();
    }

    /// Point the panel at `cwd`: where a terminal opened from now on starts.
    /// Tabs already open keep the directory they were opened in.
    fn retarget(&mut self, (machine, cwd): (Machine, PathBuf), cx: &mut Context<Self>) {
        if self.machine != machine || self.cwd != cwd {
            self.machine = machine;
            self.project_root = machine.settle(&cwd);
            self.cwd = cwd;
            if self.directory.is_some() {
                self.watch_root(cx);
            }
        }
    }

    /// Read again what the panel shows whenever something under
    /// `project_root` changes.
    fn watch_root(&mut self, cx: &mut Context<Self>) {
        if self.directory.as_ref().is_some_and(|(directory, _)| {
            let directory = directory.read(cx);
            directory.machine == self.machine && directory.root == self.project_root
        }) {
            return;
        }
        let directory = Directory::open(
            self.machine,
            self.project_root.clone(),
            self.workspace.clone(),
            cx,
        );
        let changed = cx.observe(&directory, |this, _, cx| this.refresh_shown(cx));
        self.directory = Some((directory, changed));
    }

    /// Whether the files tree's toggle is drawn, and if so which way it faces.
    fn files_state(&self) -> Option<bool> {
        self.tabs.files.then_some(self.files_open)
    }

    fn launchers(&self) -> Vec<Launch> {
        [
            (self.tabs.review, Some(Launch::Review)),
            (true, Some(Launch::Terminal)),
            (self.tabs.browser, Launch::browser()),
            (self.tabs.files, Some(Launch::Files)),
        ]
        .into_iter()
        .filter_map(|(on, launch)| launch.filter(|_| on))
        .collect()
    }

    /// The launch view's line naming what the settings have switched off.
    fn switched_off(&self) -> Option<String> {
        let off: Vec<&str> = [
            (self.tabs.review || !self.offers.review, "Review"),
            (self.tabs.files || !self.offers.files, "Files"),
            (
                self.tabs.browser || !self.offers.browser || cfg!(target_os = "linux"),
                "Browser",
            ),
        ]
        .into_iter()
        .filter_map(|(on, name)| (!on).then_some(name))
        .collect();
        let names = match off.as_slice() {
            [] => return None,
            [one] => one.to_string(),
            [rest @ .., last] => format!("{} and {last}", rest.join(", ")),
        };
        let verb = if off.len() == 1 { "is" } else { "are" };
        Some(format!("{names} {verb} off in Settings"))
    }

    fn push(
        &mut self,
        content: Content,
        subscriptions: Vec<Subscription>,
        cx: &mut Context<Self>,
    ) -> usize {
        let id = self.next_id;
        self.next_id += 1;
        self.contents.insert(
            id,
            Tab {
                content,
                _subscriptions: subscriptions,
            },
        );
        self.strip.open(id);
        cx.notify();
        id
    }

    /// The tabs in the order the strip holds them.
    fn ordered(&self) -> impl Iterator<Item = (usize, &Tab)> {
        self.strip
            .tabs()
            .iter()
            .filter_map(|id| self.contents.get(id).map(|tab| (*id, tab)))
    }

    /// What the tab in front holds.
    fn front(&self) -> Option<&Tab> {
        self.strip.active().and_then(|id| self.contents.get(id))
    }

    /// Read again what the panel shows of the disk: the files tree while it
    /// is open, and the review while it is the tab in front.
    fn refresh_shown(&mut self, cx: &mut Context<Self>) {
        if self.files_open
            && let Some(files) = &self.files
        {
            files.update(cx, |files, cx| files.refresh(cx));
        }
        if let Some(Content::Review(review)) = self.front().map(|tab| &tab.content) {
            review.update(cx, |review, cx| review.refresh(cx));
        }
    }

    pub fn review(&mut self, cx: &mut Context<Self>) {
        if !self.tabs.review {
            return;
        }
        let open = self
            .ordered()
            .find(|(_, tab)| matches!(tab.content, Content::Review(_)))
            .map(|(id, _)| id);
        if let Some(id) = open {
            self.strip.activate(&id);
            self.refresh_shown(cx);
            cx.notify();
            return;
        }
        self.watch_root(cx);
        let review = cx.new(|cx| Changes::new(self.machine, self.cwd.clone(), cx));
        let open = cx.subscribe(&review, |this, _, event: &super::changes::OpenFile, cx| {
            this.open_file(event.0.clone(), cx);
        });
        let watch = cx.observe(&review, |_, _, cx| cx.notify());
        self.push(Content::Review(review), vec![open, watch], cx);
    }

    fn terminal(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let terminal = cx.new(|cx| Terminal::new(self.machine, &self.cwd, cx));
        let id = self.next_id;
        let exit = cx.subscribe_in(&terminal, window, move |this, _, _: &Exited, window, cx| {
            let focused = this.contents.get(&id).is_some_and(|tab| {
                matches!(&tab.content, Content::Terminal(terminal) if terminal.focus_handle(cx).is_focused(window))
            });
            this.remove(id, cx);
            if focused { this.focus(window, cx); }
        });
        let directory = cx.subscribe(&terminal, |_, _, _: &DirectoryChanged, cx| cx.notify());
        window.focus(&terminal.focus_handle(cx), cx);
        self.push(Content::Terminal(terminal), vec![exit, directory], cx);
    }

    fn focus(&self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(tab) = self.front() {
            match &tab.content {
                Content::Terminal(terminal) => window.focus(&terminal.focus_handle(cx), cx),
                Content::File(file) => window.focus(&file.focus_handle(cx), cx),
                #[cfg(not(target_os = "linux"))]
                Content::Browser(browser) => window.focus(&browser.focus_handle(cx), cx),
                Content::Review(_) => window.focus(&self.focus, cx),
            }
        } else {
            window.focus(&self.focus, cx);
        }
    }

    fn files(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.tabs.files {
            return;
        }
        self.watch_root(cx);
        if self.files.is_none() {
            let files = cx.new(|cx| Files::new(self.machine, self.project_root.clone(), cx));
            self.files_subscription = Some(cx.subscribe(
                &files,
                |this, _, event: &super::files::Open, cx| {
                    this.open_file(event.0.clone(), cx);
                },
            ));
            self.files = Some(files);
        } else if let Some(files) = &self.files {
            files.update(cx, |files, cx| files.refresh(cx));
        }
        self.files_open = true;
        if let Some(files) = &self.files {
            window.focus(&files.focus_handle(cx), cx);
        }
        cx.notify();
    }

    fn toggle_files(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.files_open {
            self.files_open = false;
            self.focus(window, cx);
            cx.notify();
        } else {
            self.files(window, cx);
        }
    }

    fn open_file(&mut self, path: PathBuf, cx: &mut Context<Self>) {
        self.focus_pending = true;
        let path = self.machine.settle(&path);
        let machine = self.machine;
        let open = self
            .ordered()
            .find(|(_, tab)| matches!(&tab.content, Content::File(file) if file.read(cx).machine == machine && file.read(cx).path == path))
            .map(|(id, _)| id);
        if let Some(id) = open {
            self.strip.activate(&id);
            cx.notify();
            return;
        }
        let file = cx.new(|cx| {
            let mut file = FileView::new(machine, path, self.workspace.clone(), cx);
            file.root = self.project_root.clone();
            file
        });
        let watch = cx.observe(&file, |_, _, cx| cx.notify());
        self.push(Content::File(file), vec![watch], cx);
    }

    #[cfg(not(target_os = "linux"))]
    fn browser(
        &mut self,
        id: u64,
        url: String,
        title: String,
        cx: &mut Context<Self>,
    ) -> Entity<Browser> {
        let browser = cx.new(|cx| Browser::new(id, url, title, cx));
        let changed = cx.subscribe(&browser, |_, _, _: &super::browser::Changed, cx| {
            cx.notify()
        });
        let open = cx.subscribe(&browser, |this, _, event: &super::browser::OpenTab, cx| {
            if super::browser::clearing(cx) {
                return;
            }
            let id = super::browser::new_id();
            this.browser(id, event.0.clone(), String::new(), cx);
        });
        self.push(Content::Browser(browser.clone()), vec![changed, open], cx);
        browser
    }

    #[cfg(not(target_os = "linux"))]
    fn new_browser(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.tabs.browser || super::browser::clearing(cx) {
            return;
        }
        let id = super::browser::new_id();
        let browser = self.browser(id, super::browser::home(cx), String::new(), cx);
        let address = browser.read(cx).address_focus(cx);
        window.focus(&address, cx);
    }

    /// The browser tabs, in strip order, each with whether it is in front.
    #[cfg(not(target_os = "linux"))]
    pub(crate) fn browsers(&self) -> Vec<(Entity<Browser>, bool)> {
        let front = self.strip.active().copied();
        self.ordered()
            .filter_map(|(id, tab)| match &tab.content {
                Content::Browser(browser) => Some((browser.clone(), front == Some(id))),
                _ => None,
            })
            .collect()
    }

    /// Open a browser tab on `url`, in front — for an agent. `None` where the
    /// settings switch browser tabs off.
    #[cfg(not(target_os = "linux"))]
    pub(crate) fn open_browser(
        &mut self,
        url: String,
        cx: &mut Context<Self>,
    ) -> Option<Entity<Browser>> {
        if !self.tabs.browser || super::browser::clearing(cx) {
            return None;
        }
        let id = super::browser::new_id();
        Some(self.browser(id, url, String::new(), cx))
    }

    #[cfg(not(target_os = "linux"))]
    pub(crate) fn activate_browser(&mut self, browser: &Entity<Browser>, cx: &mut Context<Self>) {
        let id = self.ordered().find_map(|(id, tab)| {
            matches!(&tab.content, Content::Browser(held) if held == browser).then_some(id)
        });
        if let Some(id) = id {
            self.strip.activate(&id);
            cx.notify();
        }
    }

    /// Step to the tab `step` along, wrapping at the ends — the row is a ring,
    /// the way a browser's is.
    ///
    /// The focus goes with it: the chord is pressed with the hand in the panel,
    /// and a tab shown without the focus following leaves the next keystroke in
    /// the one that was left.
    fn cycle(&mut self, step: isize, window: &mut Window, cx: &mut Context<Self>) {
        if self.strip.len() < 2 {
            return;
        }
        self.strip.cycle(step);
        self.focus(window, cx);
        cx.notify();
    }

    fn remove(&mut self, id: usize, cx: &mut Context<Self>) {
        if !self.strip.close(&id) {
            return;
        }
        let _tab = self.contents.remove(&id);
        #[cfg(not(target_os = "linux"))]
        if let Some(Tab {
            content: Content::Browser(browser),
            ..
        }) = _tab
        {
            browser.update(cx, |browser, cx| browser.close(cx));
        }
        if self.closing == Some(id) {
            self.closing = None;
        }
        cx.notify();
    }

    /// Let go of the browser tabs' pages. The tabs stay, and load again when
    /// drawn.
    #[cfg(not(target_os = "linux"))]
    fn stop_browsers(&mut self, cx: &mut Context<Self>) {
        for (_, tab) in self.ordered() {
            if let Content::Browser(browser) = &tab.content {
                browser.update(cx, |browser, cx| browser.close(cx));
            }
        }
    }

    #[cfg(not(target_os = "linux"))]
    pub(crate) fn close_browsers(&mut self, cx: &mut Context<Self>) {
        if let Some(saved) = &mut self.restore_pending {
            saved.remove_browsers();
        }
        let ids: Vec<_> = self
            .ordered()
            .filter(|(_, tab)| matches!(tab.content, Content::Browser(_)))
            .map(|(id, _)| id)
            .collect();
        for id in ids {
            self.remove(id, cx);
        }
    }

    fn close(&mut self, id: usize, window: &mut Window, cx: &mut Context<Self>) {
        let dirty = matches!(
            self.contents.get(&id).map(|tab| &tab.content),
            Some(Content::File(file)) if file.read(cx).dirty(cx)
        );
        if dirty {
            self.closing = Some(id);
            self.strip.activate(&id);
            cx.notify();
        } else {
            self.remove(id, cx);
            self.focus(window, cx);
        }
    }

    fn choose(&mut self, launch: Launch, window: &mut Window, cx: &mut Context<Self>) {
        match launch {
            Launch::Review => self.review(cx),
            Launch::Terminal => self.terminal(window, cx),
            #[cfg(not(target_os = "linux"))]
            Launch::Browser => self.new_browser(window, cx),
            Launch::Files => self.files(window, cx),
        }
        cx.notify();
    }

    /// The `+` menu: a row per kind of tab, and what choosing one opens.
    #[allow(clippy::type_complexity)]
    fn launch_menu(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> (
        Vec<Item>,
        impl Fn(&mut Self, &[usize], &mut Window, &mut Context<Self>) + use<>,
    ) {
        let launchers = self.launchers();
        let items = Self::items(&launchers, window, cx);
        let choose =
            move |this: &mut Self, path: &[usize], window: &mut Window, cx: &mut Context<Self>| {
                if let Some(launch) = path.first().and_then(|ix| launchers.get(*ix)) {
                    this.choose(*launch, window, cx);
                }
            };
        (items, choose)
    }

    fn items(launchers: &[Launch], window: &Window, cx: &App) -> Vec<Item> {
        launchers
            .iter()
            .map(|launch| {
                let item = Item::action(launch.label()).with_icon(launch.icon());
                match launch {
                    Launch::Review => {
                        item.with_shortcut(&crate::view::window::root::OpenReview, window, cx)
                    }
                    Launch::Terminal => {
                        item.with_shortcut_in(&NewTerminal, "SessionPanel", window, cx)
                    }
                    #[cfg(not(target_os = "linux"))]
                    Launch::Browser => item,
                    Launch::Files => {
                        item.with_shortcut(&crate::view::window::root::OpenFiles, window, cx)
                    }
                }
            })
            .collect()
    }
}

/// Close browser tabs in every window and saved project before clearing a store.
#[cfg(not(target_os = "linux"))]
pub(crate) fn close_all_browsers(cx: &mut gpui::App) -> std::io::Result<()> {
    persistence::remove_saved_browsers()?;
    for handle in cx.windows() {
        let Some(handle) = handle.downcast::<Cydonia>() else {
            continue;
        };
        let _ = handle.update(cx, |root, _, cx| {
            for panel in root.right_panels.values().chain(&root.library_panel) {
                panel.update(cx, |panel, cx| panel.close_browsers(cx));
            }
            root.save_panel_layout(cx);
            cx.notify();
        });
    }
    super::browser::forget_all(cx);
    // A rendered frame retains native page surfaces until it is replaced.
    for handle in cx.windows() {
        if let Some(handle) = handle.downcast::<Cydonia>() {
            let _ = cx.update_window(handle.into(), |_, window, cx| {
                window.refresh();
                window.draw(cx).clear(cx);
            });
        }
    }
    Ok(())
}

impl Render for Panel {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.restore_tabs(window, cx);
        if self.focus_pending {
            self.focus_pending = false;
            self.focus(window, cx);
        }
        let theme = Theme::of(cx).clone();
        let floating = self
            .workspace
            .upgrade()
            .is_some_and(|workspace| workspace.read(cx).settings.appearance.floating);
        // Floating, the panel is a card. While its tab row is part of the
        // window's top row, the row is on the chrome over the card, lined up
        // with it, and the card holds the rest.
        let on_chrome = floating && self.on_top;
        let surface = || match self.focus_watch.within() {
            true => bezel::ui::window::content(true, cx),
            false => bezel::ui::window::resting(cx),
        };
        let (outer, card) = match (floating, on_chrome) {
            (true, true) => (div(), surface()),
            (true, false) => (surface(), div()),
            (false, _) => (div(), div()),
        };
        let launchers = self.launchers();
        let popup = self
            .menu
            .render("panel-menu", |this| &mut this.menu, window, cx);
        let active_file = self.front().and_then(|tab| {
            if let Content::File(file) = &tab.content {
                Some(file.clone())
            } else {
                None
            }
        });
        if self.files_open
            && let Some(files) = &self.files
        {
            let selected = active_file.as_ref().map(|file| file.read(cx).path.clone());
            files.update(cx, |files, cx| files.reveal(selected, cx));
        }
        let status = self
            .front()
            .map(|tab| match &tab.content {
                Content::File(file) => file.update(cx, |file, cx| {
                    file.status_bar(self.files_state(), window, cx)
                }),
                Content::Review(review) => {
                    review.update(cx, |review, cx| review.status_bar(self.files_state(), cx))
                }
                Content::Terminal(terminal) => {
                    let directory = &terminal.read(cx).directory;
                    super::status::bar(&theme)
                        .child(super::status::path(
                            directory,
                            directory.display().to_string(),
                        ))
                        .children(
                            self.files_state()
                                .map(|open| super::status::files_toggle(open, &theme)),
                        )
                        .into_any_element()
                }
                #[cfg(not(target_os = "linux"))]
                Content::Browser(_) => super::status::bar(&theme)
                    .children(
                        self.files_state()
                            .map(|open| super::status::files_toggle(open, &theme)),
                    )
                    .into_any_element(),
            })
            .unwrap_or_else(|| {
                super::status::bar(&theme)
                    .child(super::status::path(
                        &self.project_root,
                        self.project_root.display().to_string(),
                    ))
                    .children(
                        self.files_state()
                            .map(|open| super::status::files_toggle(open, &theme)),
                    )
                    .into_any_element()
            });
        let body: AnyElement = self
            .front()
            .map(|tab| match &tab.content {
                Content::Review(review) => review.clone().into_any_element(),
                Content::Terminal(terminal) => terminal.clone().into_any_element(),
                Content::File(file) => file.clone().into_any_element(),
                #[cfg(not(target_os = "linux"))]
                Content::Browser(browser) => browser.clone().into_any_element(),
            })
            .unwrap_or_else(|| {
                div()
                    .size_full()
                    .flex()
                    .flex_col()
                    .justify_center()
                    .gap(px(6.))
                    .p(px(24.))
                    .children(launchers.into_iter().enumerate().map(|(index, launch)| {
                        div()
                            .id(("panel-launch", index))
                            .h(px(42.))
                            .flex()
                            .items_center()
                            .gap(px(12.))
                            .px(px(12.))
                            .rounded(px(8.))
                            .bg(theme.element_hover)
                            .cursor_pointer()
                            .on_click(cx.listener(move |this, _, window, cx| {
                                this.choose(launch, window, cx)
                            }))
                            .child(
                                icons::icon(launch.icon())
                                    .size(px(16.))
                                    .text_color(theme.text_muted),
                            )
                            .child(launch.label())
                    }))
                    .children(self.switched_off().map(|line| {
                        let bright = theme.text;
                        div()
                            .id("panel-switched-off")
                            .pt(px(6.))
                            .text_style(TextStyle::Caption)
                            .text_color(theme.text_muted)
                            .cursor_pointer()
                            .hover(move |text| text.text_color(bright))
                            .child(line)
                            .on_click(cx.listener(|_, _, _, cx| cx.emit(OpenFeatures)))
                    }))
                    .into_any_element()
            });
        outer
            .flex_1()
            .min_w_0()
            .min_h_0()
            .flex()
            .flex_col()
            .key_context("SessionPanel")
            .track_focus(&self.focus)
            .on_mouse_down(
                gpui::MouseButton::Left,
                cx.listener(|this, _, window, cx| {
                    if !this.focus.contains_focused(window, cx) {
                        this.focus(window, cx);
                    }
                }),
            )
            .on_action(
                cx.listener(|this, action: &super::files::ToggleFilter, window, cx| {
                    if !this.tabs.files {
                        return;
                    }
                    if !this.files_open {
                        this.files(window, cx);
                    }
                    if let Some(files) = &this.files {
                        files.update(cx, |files, cx| files.toggle_filter(action, window, cx));
                    }
                }),
            )
            .on_action(cx.listener(|this, _: &ToggleFiles, window, cx| {
                this.toggle_files(window, cx);
            }))
            .on_action(cx.listener(|this, _: &OpenFile, window, cx| this.files(window, cx)))
            .on_action(cx.listener(|this, _: &NewTerminal, window, cx| this.terminal(window, cx)))
            .on_action(cx.listener(
                |this, _: &crate::view::window::menubar::CloseWindow, window, cx| {
                    if let Some(id) = this.strip.active().copied() {
                        this.close(id, window, cx);
                    }
                },
            ))
            .on_action(cx.listener(|this, _: &CloseTab, window, cx| {
                if let Some(id) = this.strip.active().copied() {
                    this.close(id, window, cx);
                }
            }))
            .on_action(cx.listener(|this, _: &NextTab, window, cx| this.cycle(1, window, cx)))
            .on_action(cx.listener(|this, _: &PrevTab, window, cx| this.cycle(-1, window, cx)))
            .child(
                root::band()
                    .h(px(root::CARD_ROW_HEIGHT))
                    .pl(px(root::CARD_EDGE))
                    .pr(px(match self.on_top {
                        true => {
                            chrome::Corners {
                                left: false,
                                right: true,
                                tall: false,
                            }
                            .trail(0., window, cx)
                                - root::card_gap(floating)
                        }
                        false => root::CARD_EDGE,
                    }))
                    .gap(px(6.))
                    // The strip only while it holds a tab.
                    .when(!self.strip.is_empty(), |band| {
                        band.child(
                            self.reorder
                                .bar(
                                    "panel-tabs",
                                    &self.strip,
                                    self.ordered().map(|(id, tab)| {
                                        let icon = match &tab.content {
                                            Content::Review(_) => icons::development::GitCompare,
                                            Content::Terminal(_) => icons::development::Terminal,
                                            Content::File(_) => icons::files::File,
                                            #[cfg(not(target_os = "linux"))]
                                            Content::Browser(_) => icons::navigation::Globe,
                                        };
                                        // The path is the tooltip and the last component is
                                        // the name: several tabs can be named the same.
                                        let (name, path, dirty) = match &tab.content {
                                            Content::Review(_) => {
                                                ("Review".to_string(), "Review".to_string(), false)
                                            }
                                            Content::Terminal(terminal) => {
                                                let path = &terminal.read(cx).directory;
                                                (
                                                    path.file_name()
                                                        .unwrap_or(path.as_os_str())
                                                        .to_string_lossy()
                                                        .into_owned(),
                                                    path.display().to_string(),
                                                    false,
                                                )
                                            }
                                            #[cfg(not(target_os = "linux"))]
                                            Content::Browser(browser) => {
                                                let browser = browser.read(cx);
                                                (
                                                    browser.title().to_owned(),
                                                    browser.url().to_owned(),
                                                    false,
                                                )
                                            }
                                            Content::File(file) => {
                                                let file = file.read(cx);
                                                (
                                                    file.path
                                                        .file_name()
                                                        .unwrap_or_default()
                                                        .to_string_lossy()
                                                        .into_owned(),
                                                    file.path.display().to_string(),
                                                    file.dirty(cx),
                                                )
                                            }
                                        };
                                        let name = gpui::SharedString::from(name);
                                        let mut label =
                                            tabs::Label::new(name.clone()).with_icon(icon);
                                        // Unsaved work is the mark rather than a bullet in
                                        // the name: the name truncates and the mark does
                                        // not.
                                        if dirty {
                                            label = label.mark(
                                                icons::Icon::glyph(icons::glyph::CircleSmall)
                                                    .solid(),
                                            );
                                        }
                                        let state = match self.strip.active() == Some(&id) {
                                            true => tabs::State::Focused,
                                            false => tabs::State::Resting,
                                        };
                                        let key = gpui::SharedString::from(format!("panel-{id}"));
                                        let label = layout::tab_label(
                                            &theme,
                                            &key,
                                            label,
                                            floating,
                                            cx.listener(move |this, _, window, cx| {
                                                this.close(id, window, cx)
                                            }),
                                        );
                                        let tab = tabs::tab(&theme, key, label, state)
                                            .with_tooltip(move |window, cx| {
                                                Tooltip::text(path.clone(), window, cx)
                                            })
                                            .on_click(cx.listener(move |this, _, window, cx| {
                                                this.strip.activate(&id);
                                                this.refresh_shown(cx);
                                                this.focus(window, cx);
                                                cx.notify();
                                            }));
                                        (id, tab)
                                    }),
                                )
                                .on_track(layout::tab_track(floating))
                                .on_reorder(cx.listener(|this, moved: &tabs::Move, _, cx| {
                                    this.strip.reorder(moved.from, moved.to);
                                    cx.notify();
                                })),
                        )
                    })
                    .child(
                        div()
                            .relative()
                            .flex_none()
                            .child(
                                theme
                                    .icon_button(
                                        icons::math::Plus,
                                        ButtonStyle::Ghost,
                                        Some(Fade::new(Painter::of(cx), "panel-add")),
                                    )
                                    .id("panel-add")
                                    .flex_none()
                                    .with_tooltip(|window, cx| Tooltip::text("New tab", window, cx))
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        ContextMenu::toggle(
                                            this,
                                            |this| &mut this.menu,
                                            (),
                                            Place::Below,
                                            Self::launch_menu,
                                            window,
                                            cx,
                                        );
                                    }))
                                    .map(|el| {
                                        ContextMenu::trigger(el, |this| &mut this.menu, (), cx)
                                    }),
                            )
                            .children(popup),
                    ),
            )
            .child(
                card.flex_1()
                    .min_h_0()
                    .flex()
                    .flex_col()
                    .when_some(self.closing, |panel, id| {
                        panel.child(
                            div()
                                .p(px(8.))
                                .text_style(TextStyle::Caption)
                                .child("Save changes before closing?")
                                .child(
                                    div()
                                        .flex()
                                        .gap(px(12.))
                                        .child(
                                            div()
                                                .id("file-close-save")
                                                .cursor_pointer()
                                                .child("Save and close")
                                                .on_click(cx.listener(
                                                    move |this, _, window, cx| {
                                                        let file = this.contents.get(&id).and_then(
                                                            |tab| match &tab.content {
                                                                Content::File(file) => {
                                                                    Some(file.clone())
                                                                }
                                                                _ => None,
                                                            },
                                                        );
                                                        let Some(file) = file else {
                                                            return;
                                                        };
                                                        let saved = file.update(cx, |file, cx| {
                                                            file.save(false, cx)
                                                        });
                                                        cx.spawn_in(
                                                            window,
                                                            async move |this, cx| {
                                                                if saved.await {
                                                                    let _ = this.update_in(
                                                                        cx,
                                                                        |this, window, cx| {
                                                                            this.remove(id, cx);
                                                                            this.focus(window, cx);
                                                                        },
                                                                    );
                                                                }
                                                            },
                                                        )
                                                        .detach();
                                                    },
                                                )),
                                        )
                                        .child(
                                            div()
                                                .id("file-close-discard")
                                                .cursor_pointer()
                                                .child("Discard")
                                                .on_click(cx.listener(
                                                    move |this, _, window, cx| {
                                                        this.remove(id, cx);
                                                        this.focus(window, cx);
                                                    },
                                                )),
                                        )
                                        .child(
                                            div()
                                                .id("file-close-cancel")
                                                .cursor_pointer()
                                                .child("Cancel")
                                                .on_click(cx.listener(|this, _, _, cx| {
                                                    this.closing = None;
                                                    cx.notify();
                                                })),
                                        ),
                                ),
                        )
                    })
                    .child(
                        div()
                            .flex_1()
                            .min_h_0()
                            .flex()
                            .on_drag_move(cx.listener(
                                |this, event: &DragMoveEvent<FilesResize>, _, cx| {
                                    let available = f32::from(event.bounds.size.width);
                                    let min = 80_f32.min(available / 2.);
                                    this.files_width =
                                        f32::from(event.bounds.right() - event.event.position.x)
                                            .clamp(min, (available * 0.8).max(min));
                                    cx.notify();
                                },
                            ))
                            .when(!(self.files_open && self.strip.is_empty()), |row| {
                                row.child(div().flex_1().min_w_0().child(body))
                            })
                            .when(self.files_open, |row| {
                                row.children(self.files.clone().map(|files| {
                                    div()
                                        .when(self.strip.is_empty(), |tree| tree.flex_1().w_full())
                                        .when(!self.strip.is_empty(), |tree| {
                                            tree.w(px(self.files_width))
                                                .max_w(gpui::relative(0.8))
                                                .flex_none()
                                        })
                                        .relative()
                                        .child(files)
                                        .when(!self.strip.is_empty(), |tree| {
                                            tree.child(
                                                crate::view::component::divider::divider(
                                                    &theme,
                                                    Axis::Horizontal,
                                                )
                                                .id("files-split")
                                                .absolute()
                                                .top_0()
                                                .left(
                                                    px(-crate::view::component::divider::HIT / 2.),
                                                )
                                                .on_drag(FilesResize, |_, _, _, cx| {
                                                    cx.new(|_| Empty)
                                                }),
                                            )
                                        })
                                }))
                            }),
                    )
                    .child(status),
            )
    }
}

impl Cydonia {
    #[cfg(not(target_os = "linux"))]
    pub(crate) fn reveal_browser_panel(&mut self, panel: &Entity<Panel>, cx: &mut Context<Self>) {
        let cwd = {
            let panel = panel.read(cx);
            (panel.machine, panel.cwd.clone())
        };
        self.changes_shown.insert(cwd.clone(), true);
        if self.shell_cwd(cx).as_ref() == Some(&cwd) {
            self.changes_for = Some(cwd);
            self.changes_open = true;
            self.changes = Some(panel.clone());
        }
        self.save_panel_layout(cx);
        cx.notify();
    }
    /// Open `path` in a file tab in the panel for the directory in front, at
    /// `line` where one is given, putting the panel up. `false` where no tab
    /// could be opened: no directory in front, or file tabs switched off.
    pub(crate) fn open_file_in_panel(
        &mut self,
        path: PathBuf,
        line: Option<usize>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if !self.workspace.read(cx).settings.features.panel.files {
            return false;
        }
        self.set_changes_open(true, cx);
        self.sync_changes(window, cx);
        let Some(panel) = self.changes.clone() else {
            return false;
        };
        panel.update(cx, |panel, cx| {
            panel.restore_tabs(window, cx);
            panel.open_file(path, cx);
            if let Some(line) = line
                && let Some(tab) = panel.front()
                && let Content::File(file) = &tab.content
            {
                file.update(cx, |file, cx| file.go_to_line(line, cx));
            }
            panel.focus(window, cx);
        });
        cx.notify();
        true
    }

    pub(crate) fn toggle_files(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.changes_open
            && let Some(panel) = self.changes.clone()
        {
            panel.update(cx, |panel, cx| panel.toggle_files(window, cx));
        } else {
            self.show_files(window, cx);
        }
    }

    pub(crate) fn show_files(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.set_changes_open(true, cx);
        self.sync_changes(window, cx);
        if let Some(panel) = self.changes.clone() {
            panel.update(cx, |panel, cx| panel.files(window, cx));
        }
        cx.notify();
    }

    pub(crate) fn show_changes(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.set_changes_open(true, cx);
        self.sync_changes(window, cx);
        if let Some(panel) = self.changes.clone() {
            panel.update(cx, |panel, cx| {
                panel.restore_tabs(window, cx);
                panel.review(cx);
                panel.focus(window, cx);
            });
        }
        cx.notify();
    }

    pub(crate) fn toggle_changes(
        &mut self,
        _: &ToggleChanges,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.set_changes_open(!self.changes_open, cx);
        if !self.changes_open {
            if let Some(focus) = self.composer_focus_handle(cx) {
                window.focus(&focus, cx);
            }
        } else {
            self.sync_changes(window, cx);
            if let Some(panel) = self.changes.clone() {
                panel.update(cx, |panel, cx| panel.focus(window, cx));
            }
        }
        cx.notify();
    }

    /// Put the panel up or down for the directory in front, and write that
    /// down.
    ///
    /// Written on the change and not at the quit: ⌘Q, a crash and a killed
    /// `cargo run` all end the process without running a release hook, which is
    /// the same reason the panel's width is written on a settle — see
    /// [`Cydonia::save_panel_layout_settled`].
    fn set_changes_open(&mut self, open: bool, cx: &mut Context<Self>) {
        // Which directory this is about, in case the first sync of the frame
        // has not run yet: leaving it unanswered would let `follow_changes`
        // read the saved bit back over what was just pressed. With none, there
        // is nothing for the panel to show.
        self.changes_for = self.changes_for.take().or_else(|| self.shell_cwd(cx));
        self.changes_open = open && self.changes_for.is_some();
        if let Some(cwd) = self.changes_for.clone() {
            self.changes_shown.insert(cwd, open);
        }
        self.save_panel_layout_settled(cx);
    }

    /// Carry [`Cydonia::changes_open`] from one directory to the next.
    ///
    /// The panel is a property of the directory in front, not of the window:
    /// what it was left at there is what it comes back as, and a directory
    /// with nothing written down for it opens with the panel up. A directory
    /// first seen this run is read off disk once and kept, which is what
    /// survives a quit.
    fn follow_changes(&mut self, cx: &mut Context<Self>) {
        let active = self.shell_cwd(cx);
        if self.changes_for == active {
            return;
        }
        if let Some(previous) = self.changes_for.take() {
            self.changes_shown.insert(previous, self.changes_open);
        }
        self.changes_open = match &active {
            Some(cwd) => match self.changes_shown.get(cwd) {
                Some(open) => *open,
                None => {
                    let open = persistence::saved_panel(cwd)
                        .map_or(UNSAVED_PANEL_OPEN, |saved| saved.open);
                    self.changes_shown.insert(cwd.clone(), open);
                    open
                }
            },
            None => false,
        };
        self.changes_for = active;
    }

    pub(crate) fn sync_changes(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.follow_changes(cx);
        let here = self.shell_cwd(cx);
        // A panel outlives the directory going out of front, and is dropped
        // once nothing open leads back to it — except while it holds work
        // nobody has saved, which no amount of closing may throw away.
        let reachable = self.panel_directories(cx);
        self.right_panels.retain(|cwd, panel| {
            let kept = reachable.contains(cwd)
                || panel.read(cx).ordered().any(
                    |(_, tab)| matches!(&tab.content, Content::File(file) if file.read(cx).dirty(cx)),
                );
            #[cfg(not(target_os = "linux"))]
            if !kept {
                panel.update(cx, |panel, cx| panel.stop_browsers(cx));
            }
            kept
        });
        self.changes =
            here.filter(|_| self.changes_open)
                .map(|place| match self.library_shown(cx) {
                    true => self.library_panel(place, window, cx),
                    false => self.right_panel(place, window, cx),
                });
        let tabs = self.workspace.read(cx).settings.features.panel;
        if let Some(panel) = &self.changes {
            panel.update(cx, |panel, cx| panel.set_tabs(tabs, cx));
        }
    }

    /// Open `url` in a browser tab in the panel for the directory in front,
    /// putting the panel up. `false` where no tab could be opened: no
    /// directory in front, or browser tabs switched off.
    #[cfg(not(target_os = "linux"))]
    pub(crate) fn open_in_panel(
        &mut self,
        url: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if !self.workspace.read(cx).settings.features.panel.browser {
            return false;
        }
        self.set_changes_open(true, cx);
        self.sync_changes(window, cx);
        let Some(panel) = self.changes.clone() else {
            return false;
        };
        let opened = panel.update(cx, |panel, cx| {
            panel.restore_tabs(window, cx);
            panel.open_browser(url, cx).is_some()
        });
        cx.notify();
        opened
    }

    /// The right panel for directory `place`, made the first time it is
    /// asked for.
    pub(crate) fn right_panel(
        &mut self,
        place: (Machine, PathBuf),
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Entity<Panel> {
        if let Some(panel) = self.right_panels.get(&place) {
            return panel.clone();
        }
        let restore = persistence::saved_panel(&place);
        let panel = self.new_panel(place.clone(), restore, PanelTabs::default(), window, cx);
        self.right_panels.insert(place, panel.clone());
        panel
    }

    /// The library's right panel: one panel whichever directory is in front,
    /// holding terminals and browser tabs only. Its terminals open in the
    /// directory in front when they are opened.
    ///
    /// Not saved across launches.
    fn library_panel(
        &mut self,
        place: (Machine, PathBuf),
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Entity<Panel> {
        let panel = match &self.library_panel {
            Some(panel) => panel.clone(),
            None => {
                let offers = PanelTabs {
                    review: false,
                    files: false,
                    browser: true,
                };
                let panel = self.new_panel(place.clone(), None, offers, window, cx);
                self.library_panel = Some(panel.clone());
                panel
            }
        };
        panel.update(cx, |panel, cx| panel.retarget(place, cx));
        panel
    }

    fn new_panel(
        &mut self,
        (machine, cwd): (Machine, PathBuf),
        restore: Option<persistence::SavedPanel>,
        offers: PanelTabs,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Entity<Panel> {
        let panel = cx.new(|cx| {
            let mut panel = Panel::new(cwd.clone(), window, cx);
            panel.machine = machine;
            panel.restore_pending = restore;
            panel.project_root = machine.settle(&cwd);
            panel.workspace = self.workspace.downgrade();
            panel.offers = offers;
            panel
        });
        cx.subscribe_in(&panel, window, |this, _, _: &OpenFeatures, window, cx| {
            this.open_settings(
                Some(crate::view::window::section::Section::Features),
                window,
                cx,
            )
        })
        .detach();
        let tabs = self.workspace.read(cx).settings.features.panel;
        panel.update(cx, |panel, cx| panel.set_tabs(tabs, cx));
        panel
    }

    /// Every directory the window can still reach a panel through: the open
    /// projects, and the working directory of each of their sessions.
    ///
    /// A session's own directory is in here because it is not always its
    /// project's — a session on a worktree has its diff, its tree and its
    /// shells in the worktree.
    fn panel_directories(
        &self,
        cx: &gpui::App,
    ) -> std::collections::HashSet<(Machine, std::path::PathBuf)> {
        let workspace = self.workspace.read(cx);
        workspace
            .projects
            .iter()
            .flat_map(|project| {
                std::iter::once((project.machine, project.path.clone())).chain(
                    project
                        .chats(cx)
                        .map(|chat| (chat.session.machine, chat.cwd.clone())),
                )
            })
            .collect()
    }
}

#[cfg(test)]
#[path = "../../../tests/unit/panel.rs"]
mod tests;

#[cfg(test)]
#[path = "../../../tests/unit/right_panel.rs"]
mod right_panel_tests;

/// The control that hides and shows the right panel, at the window's top
/// right whether it is up or down.
pub(crate) fn changes_toggle<T: 'static>(open: bool, cx: &Context<T>) -> impl IntoElement + use<T> {
    let label = match open {
        true => "Hide right panel",
        false => "Show right panel",
    };
    // The column it acts on, which is this one: a left-panel glyph on the
    // right panel's own hide button pointed at the wrong side of the window.
    Theme::of(cx)
        .icon_button(
            icons::layout::PanelRight,
            ButtonStyle::Ghost,
            Some(Fade::new(Painter::of(cx), "toggle-changes")),
        )
        .id("toggle-changes")
        .flex_none()
        .with_tooltip(move |window, cx| Tooltip::text(label, window, cx))
        .on_click(|_, window, cx| window.dispatch_action(Box::new(ToggleChanges), cx))
}

//! The search palette: every open project's articles, boards and sessions,
//! raised from the sidebar's Search row. Command-Enter applies its draft to
//! the workspace — see [`crate::view::search`].
//!
//! A query also lists the menu bar's commands, matched by name or by the chord
//! bound to them; an empty one lists the commands run last. A submenu is one
//! command that opens a page of its own commands; `escape`, or `backspace` in
//! an empty query, goes back. A query starting
//! with `>` lists commands alone, and one starting with a kind's prefix,
//! `s:`, `a:` or `b:`, that kind's entries alone. A label's prefix, `l:` and
//! the label, after it or alone, lists the entries carrying that label.
//!
//! A query lists the cards and entries `@` would name for it first — see
//! [`mention::Query::rank_named`] — then the ones it is found in. A card opens in the drawer, as its chip does.
//!
//! An empty query lists what was touched last. A query is searched off disk on
//! a background thread — see [`artifact::search::disk`] — so an entry's hits
//! are as of its last write. Opening a hit in an entry's body puts the query in
//! its pane's find bar — see [`crate::view::pane::find`].

use crate::{
    model::workspace::{Opening, Showing, Workspace},
    view::{
        keymap,
        kit::{entry_search::Hit, link::mention, text::ShownPath as _},
        search::{SETTLE, search_all},
        sidebar::Row,
        window::{
            menubar::{self, Run},
            root::{ChooseAgent, Cydonia, EditAgent, NewSessionAs},
        },
    },
};
use artifact::{kind::Kind, search::Query};
use bezel::{
    gpui::{
        self, AnyElement, App, Context, DismissEvent, Entity, EventEmitter, FocusHandle, Focusable,
        FontWeight, KeyBinding, KeyBindingContextPredicate, ScrollHandle, SharedString, Task,
        WeakEntity, Window, actions, div, prelude::*, px,
    },
    theme::{TextStyle, Theme, Typeset as _},
    ui::{
        icons,
        input::{Backspace, FieldEvent, TextField},
        popover,
    },
};
use std::{path::PathBuf, rc::Rc};

const CONTEXT: &str = "CydoniaSearch";

/// Rows an empty query lists.
const RECENT: usize = 12;

/// Commands an empty query lists outside the Commands filter.
const RECENT_COMMANDS: usize = 5;

/// What a query starting with this lists: commands alone.
const COMMAND_PREFIX: char = '>';

/// Rows a query lists, at most.
pub(crate) const SHOWN: usize = 50;

const PLACEHOLDER: &str = "Search articles, boards, sessions and commands…";

const LINK_PLACEHOLDER: &str = "Link an entry…";

/// The filters in the order the chips show and `tab` steps them.
const FILTERS: [(Option<Filter>, &str); 8] = [
    (None, "All"),
    (Some(Filter::Commands), "Commands"),
    (Some(Filter::Kind(Kind::Session)), "Sessions"),
    (Some(Filter::Kind(Kind::Board)), "Boards"),
    (Some(Filter::Kind(Kind::Article)), "Articles"),
    (Some(Filter::Kind(Kind::Canvas)), "Canvases"),
    (Some(Filter::Kind(Kind::Design)), "Designs"),
    (Some(Filter::Kind(Kind::Table)), "Tables"),
];

actions!(
    cydonia_search,
    [
        ToggleSearch,
        NewTab,
        ApplySearch,
        SelectNext,
        SelectPrev,
        OpenHit,
        NextFilter,
        PrevFilter,
        Back
    ]
);

pub fn bindings(cx: &App) -> Vec<KeyBinding> {
    let ctx = Some(CONTEXT);
    vec![
        KeyBinding::new("down", SelectNext, ctx),
        KeyBinding::new("ctrl-n", SelectNext, ctx),
        KeyBinding::new("up", SelectPrev, ctx),
        KeyBinding::new("ctrl-p", SelectPrev, ctx),
        KeyBinding::new("enter", OpenHit, ctx),
        KeyBinding::load(
            "secondary-enter",
            Box::new(ApplySearch),
            ctx.map(|context| {
                KeyBindingContextPredicate::parse(context)
                    .expect("valid key context")
                    .into()
            }),
            false,
            None,
            cx,
        )
        .expect("valid key binding"),
        KeyBinding::new("escape", Back, ctx),
        KeyBinding::new("tab", NextFilter, ctx),
        KeyBinding::new("shift-tab", PrevFilter, ctx),
    ]
}

/// An entry the palette handed back while it was linking, as its link,
/// `cydonia://project#43`.
pub(crate) struct Linked {
    pub url: String,
}

/// What picking an entry does while the palette links rather than opens.
pub(crate) type OnLink = Rc<dyn Fn(&mut Cydonia, Linked, &mut Window, &mut Context<Cydonia>)>;

/// A row as the palette lists it: a command, then the entries.
#[derive(Clone, Copy)]
enum Pick<'a> {
    Command(&'a menubar::Command),
    Hit(&'a Hit),
}

/// What the palette is narrowed to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Filter {
    Kind(Kind),
    Commands,
}

/// A submenu's commands, open in the palette.
struct Page {
    name: SharedString,
    commands: Vec<menubar::Command>,
}

/// The palette, as a modal.
pub(crate) struct Palette {
    field: Entity<TextField>,
    /// The commands the focused surface could run when the palette opened.
    commands: Vec<menubar::Command>,
    /// The submenus open over [`Self::commands`], innermost last.
    pages: Vec<Page>,
    /// Which of [`Self::commands`] the field's query matches, in order.
    matched: Vec<usize>,
    /// What was touched last when the palette opened, listed for an empty
    /// query.
    recent: Vec<Row>,
    /// What the last finished listing found. Kept on screen while the next
    /// one runs, so typing does not empty the palette between keystrokes.
    hits: Vec<Hit>,
    /// Whether a search for the field's query is still running.
    searching: bool,
    /// The one kind listed, or every kind.
    filter: Option<Filter>,
    /// Rows listed at most, once filtered.
    limit: usize,
    /// Set while the palette links an entry: what picking one does in place
    /// of opening it. It lists no commands.
    linking: Option<OnLink>,
    /// Whether what is picked opens as a tab of its own rather than in the
    /// preview's place — see [`Cydonia::new_tab`].
    keep: bool,
    selected: usize,
    scroll: ScrollHandle,
    task: Option<Task<()>>,
    /// What held focus when the palette opened. A command runs from it.
    returns_to: Option<FocusHandle>,
    workspace: Entity<Workspace>,
    root: WeakEntity<Cydonia>,
}

impl Filter {
    /// What the filter is called on its chip.
    pub(crate) fn label(self) -> &'static str {
        FILTERS
            .iter()
            .find(|(filter, _)| *filter == Some(self))
            .map_or("", |(_, label)| label)
    }
}

impl Cydonia {
    pub(crate) fn toggle_search(
        &mut self,
        _: &ToggleSearch,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // Read before the field takes focus: what can run is what the
        // surface under the palette could.
        let commands = menubar::commands(window, cx);
        let (query, filter) = self.search.read(cx).draft();
        let recent = self.list(cx).recent_rows();
        let workspace = self.workspace.clone();
        let root = cx.entity().downgrade();
        self.toggle_modal(window, cx, |window, cx| {
            let mut palette = Palette::new(workspace, root, recent, window, cx);
            palette.commands = commands;
            palette.filter = filter.map(Filter::Kind);
            palette
                .field
                .update(cx, |field, cx| field.set_content(query, cx));
            palette.refresh(cx);
            palette
        });
    }

    /// Raise the palette on File › New Session As: the agents, the one ⌘N
    /// would start as selected.
    pub(crate) fn choose_agent_action(
        &mut self,
        _: &ChooseAgent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let commands = menubar::commands(window, cx);
        let recent = self.list(cx).recent_rows();
        let workspace = self.workspace.clone();
        let root = cx.entity().downgrade();
        self.toggle_modal(window, cx, |window, cx| {
            let mut palette = Palette::new(workspace, root, recent, window, cx);
            palette.commands = commands;
            palette.refresh(cx);
            palette.open_page_named("File", menubar::NEW_SESSION_AS, cx);
            palette
        });
    }

    /// Raise the palette to open an entry in a tab of its own.
    pub(crate) fn new_tab(&mut self, _: &NewTab, window: &mut Window, cx: &mut Context<Self>) {
        let recent = self.list(cx).recent_rows();
        let workspace = self.workspace.clone();
        let root = cx.entity().downgrade();
        self.toggle_modal(window, cx, |window, cx| {
            let mut palette = Palette::new(workspace, root, recent, window, cx);
            palette.keep = true;
            palette.refresh(cx);
            palette
        });
    }

    /// Raise the palette to link an entry: Enter hands the one picked to `on`
    /// rather than opening it.
    pub(crate) fn link_search(
        &mut self,
        kind: Kind,
        on: OnLink,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let recent = self.list(cx).recent_rows();
        let workspace = self.workspace.clone();
        let root = cx.entity().downgrade();
        self.toggle_modal(window, cx, |window, cx| {
            let mut palette = Palette::new(workspace, root, recent, window, cx);
            palette.linking = Some(on);
            palette.filter = Some(Filter::Kind(kind));
            palette
                .field
                .update(cx, |field, cx| field.set_placeholder(LINK_PLACEHOLDER, cx));
            palette.refresh(cx);
            palette
        });
    }
}

impl Palette {
    fn new(
        workspace: Entity<Workspace>,
        root: WeakEntity<Cydonia>,
        recent: Vec<Row>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let field = cx.new(|cx| {
            TextField::new(cx)
                .with_frame(false)
                .with_key_context(CONTEXT)
                .with_placeholder(PLACEHOLDER)
        });
        cx.subscribe(&field, |this, _, event: &FieldEvent, cx| {
            if matches!(event, FieldEvent::Changed(_)) {
                this.refresh(cx);
            }
        })
        .detach();
        Self {
            field,
            commands: Vec::new(),
            pages: Vec::new(),
            matched: Vec::new(),
            recent,
            hits: Vec::new(),
            searching: false,
            filter: None,
            limit: RECENT,
            linking: None,
            keep: false,
            selected: 0,
            scroll: ScrollHandle::new(),
            task: None,
            returns_to: window.focused(cx),
            workspace,
            root,
        }
    }

    /// The commands listed: the open page's, else the menu bar's.
    fn listed(&self) -> &[menubar::Command] {
        self.pages
            .last()
            .map_or(&self.commands, |page| &page.commands)
    }

    /// The rows the filter leaves, in order: commands, then the entries.
    fn shown(&self, cx: &App) -> Vec<Pick<'_>> {
        let only_commands = self.only_commands(cx);
        let commands = self
            .matched
            .iter()
            .filter(|_| self.kind(cx).is_none() || only_commands)
            .map(|&ix| Pick::Command(&self.listed()[ix]));
        let kind = self.kind(cx);
        let features = &self.workspace.read(cx).settings.features;
        let hits = self
            .hits
            .iter()
            .filter(|_| !only_commands)
            .filter(|hit| hit.row.kind().is_none_or(|kind| features.shows_entry(kind)))
            .filter(|hit| kind.is_none_or(|kind| hit.row.kind() == Some(kind)))
            .filter(|hit| self.linking.is_none() || self.linked(hit, cx).is_some())
            .take(self.limit)
            .map(Pick::Hit);
        commands.chain(hits).collect()
    }

    /// Whether the palette lists commands and nothing else: the Commands
    /// filter, or a query starting with [`COMMAND_PREFIX`].
    fn only_commands(&self, cx: &App) -> bool {
        self.linking.is_none()
            && (!self.pages.is_empty()
                || self.filter == Some(Filter::Commands)
                || self
                    .field
                    .read(cx)
                    .content()
                    .trim_start()
                    .starts_with(COMMAND_PREFIX))
    }

    /// Match the commands against what the field holds, less the prefix. An
    /// empty query lists the ones run last, and every other one after them
    /// under the Commands filter.
    fn match_commands(&mut self, cx: &App) {
        let recent = self.workspace.read(cx).recent_commands();
        let only = self.only_commands(cx);
        let content = self.field.read(cx).content();
        let text = content
            .trim()
            .trim_start_matches(COMMAND_PREFIX)
            .trim()
            .to_lowercase();
        if !self.pages.is_empty() {
            self.matched = self
                .listed()
                .iter()
                .enumerate()
                .filter(|(_, command)| {
                    command.name.to_lowercase().contains(&text)
                        || self
                            .detail(command, cx)
                            .is_some_and(|detail| detail.to_lowercase().contains(&text))
                })
                .map(|(ix, _)| ix)
                .collect();
            return;
        }
        if text.is_empty() {
            let keys: Vec<String> = self.commands.iter().map(menubar::Command::key).collect();
            let ran = recent
                .iter()
                .filter_map(|key| keys.iter().position(|held| held == key));
            self.matched = match only {
                true => {
                    let ran: Vec<usize> = ran.collect();
                    let rest = (0..self.commands.len()).filter(|ix| !ran.contains(ix));
                    ran.iter().copied().chain(rest).collect()
                }
                false => ran.take(RECENT_COMMANDS).collect(),
            };
            return;
        }
        let keys = menubar::query_keys(&text);
        self.matched = self
            .commands
            .iter()
            .enumerate()
            .filter(|(_, command)| {
                command.name.to_lowercase().contains(&text)
                    || keys.is_some() && command.keys == keys
            })
            .map(|(ix, _)| ix)
            .collect();
    }

    /// What the entries are searched for, less a kind's prefix. Nothing for
    /// a query of commands.
    fn query(&self, cx: &App) -> Option<Query> {
        let content = self.field.read(cx).content();
        if !self.pages.is_empty() {
            return None;
        }
        match self.linking.is_none() && content.trim_start().starts_with(COMMAND_PREFIX) {
            true => None,
            false => Query::literal(mention::Query::parse(content).rest),
        }
    }

    /// The one kind listed: the filter's, else the query's prefix's — see
    /// [`mention::Query`].
    fn kind(&self, cx: &App) -> Option<Kind> {
        match self.filter {
            Some(Filter::Kind(kind)) => Some(kind),
            Some(Filter::Commands) => None,
            None => mention::Query::parse(self.field.read(cx).content()).kind,
        }
    }

    /// The label the query's prefix names — see [`mention::Query`].
    fn label(&self, cx: &App) -> Option<String> {
        mention::Query::parse(self.field.read(cx).content()).label
    }

    fn apply(&mut self, _: &ApplySearch, _: &mut Window, cx: &mut Context<Self>) {
        if self.linking.is_some() {
            return;
        }
        let Some(query) = self.query(cx) else {
            return;
        };
        let kind = self.kind(cx);
        let _ = self.root.update(cx, |root, cx| {
            root.search
                .update(cx, |search, cx| search.apply(query, kind, cx))
        });
        cx.emit(DismissEvent);
    }

    /// List again for what the field holds. A search still running is
    /// dropped with its task.
    fn refresh(&mut self, cx: &mut Context<Self>) {
        self.match_commands(cx);
        let label = self.label(cx);
        let Some(query) = self.query(cx) else {
            self.task = None;
            self.searching = false;
            self.hits = if label.is_some() {
                Hit::named(
                    self.field.read(cx).content(),
                    self.workspace.read(cx),
                    None,
                    cx,
                )
            } else {
                Hit::recent(&self.recent)
            };
            self.limit = RECENT;
            self.selected = 0;
            cx.notify();
            return;
        };
        self.searching = true;
        let roots: Vec<PathBuf> = self
            .workspace
            .read(cx)
            .projects
            .iter()
            .map(|open| open.path.clone())
            .collect();
        self.task = Some(cx.spawn(async move |this, cx| {
            // A keystroke landing in the meantime drops this task, so a burst
            // of typing is one search.
            cx.background_executor().timer(SETTLE).await;
            let found = cx
                .background_executor()
                .spawn(async move { search_all(&roots, &query) })
                .await;
            let _ = this.update(cx, |this, cx| {
                this.hits = Hit::matching(
                    this.field.read(cx).content(),
                    found,
                    this.workspace.read(cx),
                    None,
                    cx,
                );
                this.limit = SHOWN;
                this.searching = false;
                this.selected = 0;
                cx.notify();
            });
        }));
        cx.notify();
    }

    /// What a command says beside its name: for starting a session as an
    /// agent, the agent's project, and for making an agent in a project, that
    /// project.
    fn detail(&self, command: &menubar::Command, cx: &App) -> Option<SharedString> {
        let Run::Action(action) = &command.run else {
            return None;
        };
        let action = action.as_any();
        if let Some(new) = action.downcast_ref::<EditAgent>() {
            return Some(new.workspace.as_ref()?.shown().into());
        }
        let start = action.downcast_ref::<NewSessionAs>()?;
        let identity = self.workspace.read(cx).identity(&start.identity)?;
        Some(identity.workspace.shown().into())
    }

    /// Show `page`'s commands in the palette's place, the agent a new session
    /// would start as selected.
    fn open_page(&mut self, page: Page, cx: &mut Context<Self>) {
        let resolved = self
            .workspace
            .read(cx)
            .session_identity(cx)
            .map(|identity| identity.id.clone());
        let selected = page
            .commands
            .iter()
            .position(|command| match &command.run {
                Run::Action(action) => action
                    .as_any()
                    .downcast_ref::<NewSessionAs>()
                    .is_some_and(|start| Some(&start.identity) == resolved.as_ref()),
                Run::Page(_) => false,
            })
            .unwrap_or(0);
        let name = page.name.clone();
        self.pages.push(page);
        self.field.update(cx, |field, cx| {
            field.set_content("", cx);
            field.set_placeholder(name, cx);
        });
        self.refresh(cx);
        self.selected = selected;
        cx.notify();
    }

    /// Open the page of the submenu `name` under `menu` — `File` and
    /// `New Session As` — over the menu bar's commands. Nothing where the
    /// focused surface cannot run any of it.
    pub(crate) fn open_page_named(&mut self, menu: &str, name: &str, cx: &mut Context<Self>) {
        let page = self.commands.iter().find_map(|command| match &command.run {
            Run::Page(commands)
                if command.menu.as_ref() == menu && command.name.as_ref() == name =>
            {
                Some(Page {
                    name: command.name.clone(),
                    commands: commands.clone(),
                })
            }
            _ => None,
        });
        if let Some(page) = page {
            self.open_page(page, cx);
        }
    }

    /// Go back a page, or close the palette from the first.
    fn back(&mut self, _: &Back, _: &mut Window, cx: &mut Context<Self>) {
        if self.pages.pop().is_none() {
            cx.emit(DismissEvent);
            return;
        }
        let placeholder: SharedString = match self.pages.last() {
            Some(page) => page.name.clone(),
            None => PLACEHOLDER.into(),
        };
        self.field.update(cx, |field, cx| {
            field.set_content("", cx);
            field.set_placeholder(placeholder, cx);
        });
        self.refresh(cx);
    }

    /// `backspace` in an empty query goes back a page; anywhere else it is
    /// the field's.
    fn backspace(&mut self, _: &Backspace, window: &mut Window, cx: &mut Context<Self>) {
        if self.pages.is_empty() || !self.field.read(cx).content().is_empty() {
            cx.propagate();
            return;
        }
        cx.stop_propagation();
        self.back(&Back, window, cx);
    }

    fn linked(&self, hit: &Hit, cx: &App) -> Option<Linked> {
        hit.link(self.workspace.read(cx), cx)
            .map(|url| Linked { url })
    }

    fn pick_link(&mut self, url: String, window: &mut Window, cx: &mut Context<Self>) {
        let Some(on) = self.linking.clone() else {
            return;
        };
        let _ = self.root.update(cx, |root, cx| {
            on(root, Linked { url }, window, cx);
            cx.notify();
        });
        cx.emit(DismissEvent);
    }

    fn select_next(&mut self, _: &SelectNext, _: &mut Window, cx: &mut Context<Self>) {
        self.step_hit(1, cx);
    }

    fn select_prev(&mut self, _: &SelectPrev, _: &mut Window, cx: &mut Context<Self>) {
        self.step_hit(-1, cx);
    }

    fn step_hit(&mut self, by: isize, cx: &mut Context<Self>) {
        let len = self.shown(cx).len();
        if len == 0 {
            return;
        }
        let at = (self.selected as isize + by).rem_euclid(len as isize) as usize;
        self.selected = at;
        // The list's children count a heading before each section.
        let commands = self
            .shown(cx)
            .iter()
            .filter(|pick| matches!(pick, Pick::Command(_)))
            .count();
        let headings = match at < commands {
            true => 1,
            false => usize::from(commands > 0) + 1,
        };
        self.scroll.scroll_to_item(at + headings);
        cx.notify();
    }

    fn open_selected(&mut self, _: &OpenHit, window: &mut Window, cx: &mut Context<Self>) {
        self.open_hit(self.selected, window, cx);
    }

    /// Open a hit, and mark the query in it where it was found in the body. A
    /// command runs on the surface the palette was raised over.
    fn open_hit(&mut self, ix: usize, window: &mut Window, cx: &mut Context<Self>) {
        let hit = match self.shown(cx).get(ix).copied() {
            Some(Pick::Hit(hit)) => hit.clone(),
            Some(Pick::Command(command)) => {
                let action = match &command.run {
                    Run::Action(action) => action.boxed_clone(),
                    Run::Page(commands) => {
                        let page = Page {
                            name: command.name.clone(),
                            commands: commands.clone(),
                        };
                        self.open_page(page, cx);
                        return;
                    }
                };
                let key = command.key();
                self.workspace
                    .update(cx, |workspace, _| workspace.ran_command(key));
                if let Some(back) = &self.returns_to {
                    window.focus(back, cx);
                }
                cx.emit(DismissEvent);
                window.dispatch_action(action, cx);
                return;
            }
            None => return,
        };
        if self.linking.is_some() {
            if let Some(linked) = self.linked(&hit, cx) {
                self.pick_link(linked.url, window, cx);
            }
            return;
        }
        cx.emit(DismissEvent);
        let query = self.field.read(cx).content().clone();
        let keep = self.keep;
        let _ = self.root.update(cx, |root, cx| {
            if let Some(reference) = &hit.reference {
                root.open_reference(reference, window, cx);
                cx.notify();
                return;
            }
            let opening = match keep {
                true => Opening::Kept,
                false => Opening::Preview,
            };
            root.open_row(&hit.row, opening, window, cx);
            if hit.snippet.is_some()
                && let Some(pane) = root.leaf().cloned()
            {
                pane.update(cx, |pane, cx| {
                    pane.finding = true;
                    pane.find_field
                        .update(cx, |field, cx| field.set_content(query, cx));
                    pane.push_find(cx);
                });
            }
            cx.notify();
        });
    }

    /// While linking, the last turns of the session the selection is on.
    fn link_preview(&self, window: &mut Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        self.linking.as_ref()?;
        let Some(Pick::Hit(Hit {
            row:
                Row::Entry {
                    showing: Showing::Session(id),
                    ..
                },
            ..
        })) = self.shown(cx).get(self.selected).copied()
        else {
            return None;
        };
        let id = *id;
        let theme = Theme::of(cx).clone();
        let count = self.workspace.update(cx, |workspace, cx| {
            workspace.load_history(id, cx);
            let chat = workspace.session(id, cx)?;
            Some(artifact::session::chat::turns(&chat.items).len())
        });
        let body = count.map(|count| {
            let from = count.saturating_sub(crate::view::kit::link::PREVIEW_TURNS);
            let (workspace, root) = (self.workspace.clone(), self.root.clone());
            window
                .use_keyed_state(
                    SharedString::from(format!("search-preview-{id}-{from}-{count}")),
                    cx,
                    move |_, cx| {
                        crate::view::component::transcript::SessionView::new(
                            id,
                            None,
                            crate::view::component::transcript::Drawn::Excerpt { from, to: count },
                            crate::view::kit::link::CARD_WIDTH,
                            workspace,
                            root,
                            cx,
                        )
                    },
                )
                .into_any_element()
        });
        Some(
            div()
                .id("search-preview")
                .w(px(280.))
                .flex_none()
                .border_l_1()
                .border_color(theme.border)
                .map(|el| bezel::ui::scroll::scrolls(el, bezel::ui::scroll::Axes::Vertical))
                .children(body)
                .into_any_element(),
        )
    }

    fn next_filter(&mut self, _: &NextFilter, _: &mut Window, cx: &mut Context<Self>) {
        self.step_filter(1, cx);
    }

    fn prev_filter(&mut self, _: &PrevFilter, _: &mut Window, cx: &mut Context<Self>) {
        self.step_filter(-1, cx);
    }

    fn step_filter(&mut self, by: isize, cx: &mut Context<Self>) {
        let filters = self.filters(cx);
        let at = filters
            .iter()
            .position(|(kind, _)| *kind == self.filter)
            .unwrap_or(0) as isize;
        let at = (at + by).rem_euclid(filters.len() as isize) as usize;
        self.set_filter(filters[at].0, cx);
    }

    /// Linking keeps the kind chosen by the slash menu.
    fn filters(&self, cx: &App) -> Vec<(Option<Filter>, &'static str)> {
        let features = &self.workspace.read(cx).settings.features;
        FILTERS
            .into_iter()
            .filter(|(kind, _)| match self.linking {
                Some(_) => *kind == self.filter,
                None => match kind {
                    Some(Filter::Kind(kind)) => features.shows_entry(*kind),
                    _ => true,
                },
            })
            .collect()
    }

    fn set_filter(&mut self, filter: Option<Filter>, cx: &mut Context<Self>) {
        self.filter = filter;
        self.match_commands(cx);
        self.selected = 0;
        self.scroll.scroll_to_item(0);
        cx.notify();
    }

    /// The foot of the palette: the kinds to narrow to, and the keys.
    fn palette_footer(&self, cx: &mut Context<Self>) -> AnyElement {
        let theme = Theme::of(cx).clone();
        let hint = |keys: &'static str, what: &'static str| {
            div()
                .flex()
                .flex_row()
                .items_center()
                .gap(px(4.))
                .child(popover::kbd_hint(&theme, keys))
                .child(what)
        };
        div()
            .flex_none()
            .flex()
            .flex_row()
            .items_center()
            .justify_between()
            .px(px(10.))
            .py(px(6.))
            .border_t_1()
            .border_color(theme.border)
            .text_style(TextStyle::Subheadline)
            .text_color(theme.text_faint)
            .child(self.filter_chips(cx))
            .child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap(px(10.))
                    .child(hint("⇥", "Filter"))
                    .child(hint(
                        "↵",
                        match self.linking {
                            Some(_) => "Link",
                            None => "Open",
                        },
                    )),
            )
            .into_any_element()
    }

    /// The kinds to narrow to.
    fn filter_chips(&self, cx: &mut Context<Self>) -> AnyElement {
        let theme = Theme::of(cx).clone();
        div()
            .flex()
            .flex_row()
            .gap(px(4.))
            .children(
                self.filters(cx)
                    .into_iter()
                    .enumerate()
                    .map(|(ix, (kind, label))| {
                        let on = kind == self.filter;
                        div()
                            .id(("search-filter", ix))
                            .px(px(8.))
                            .py(px(2.))
                            .rounded_full()
                            .border_1()
                            .cursor_pointer()
                            .text_style(TextStyle::Subheadline)
                            .when(on, |chip| {
                                chip.bg(theme.element_active)
                                    .border_color(theme.border)
                                    .text_color(theme.text)
                            })
                            .when(!on, |chip| {
                                chip.border_color(gpui::transparent_black())
                                    .text_color(theme.text_muted)
                                    .hover(|chip| chip.bg(theme.element_hover))
                            })
                            .child(label)
                            .on_click(cx.listener(move |this, _, _, cx| {
                                cx.stop_propagation();
                                this.set_filter(kind, cx);
                            }))
                    }),
            )
            .into_any_element()
    }

    fn command_row(
        &self,
        ix: usize,
        command: &menubar::Command,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let theme = Theme::of(cx).clone();
        let selected = ix == self.selected;
        div()
            .id(("search-hit", ix))
            .flex()
            .flex_row()
            .items_center()
            .gap(px(10.))
            .px(px(8.))
            .py(px(6.))
            .rounded(px(Theme::control_radius()))
            .cursor_pointer()
            .when(selected, |el| el.bg(theme.element_active))
            .when(!selected, |el| el.hover(|el| el.bg(theme.element_hover)))
            .child(
                icons::icon(icons::development::SquareTerminal)
                    .size(px(14.))
                    .text_color(theme.text_muted),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .text_style(TextStyle::Body)
                    .text_color(theme.text)
                    .child(command.name.clone()),
            )
            .child(
                div()
                    .flex_none()
                    .text_style(TextStyle::Subheadline)
                    .text_color(theme.text_faint)
                    .child(match self.pages.is_empty() {
                        true => command.menu.clone(),
                        false => self.detail(command, cx).unwrap_or_default(),
                    }),
            )
            .children(
                command
                    .shortcut
                    .clone()
                    .map(|chord| popover::kbd_hint(&theme, chord)),
            )
            .when(matches!(command.run, Run::Page(_)), |row| {
                row.child(
                    icons::icon(icons::arrows::ChevronRight)
                        .size(px(14.))
                        .text_color(theme.text_faint),
                )
            })
            .on_click(cx.listener(move |this, _, window, cx| {
                cx.stop_propagation();
                this.open_hit(ix, window, cx);
            }))
            .into_any_element()
    }

    fn hit_row(&self, ix: usize, hit: &Hit, cx: &mut Context<Self>) -> AnyElement {
        hit.render(ix, ix == self.selected, self.workspace.read(cx), cx)
            .on_click(cx.listener(move |this, _, window, cx| {
                cx.stop_propagation();
                this.open_hit(ix, window, cx);
            }))
            .into_any_element()
    }
}

impl EventEmitter<DismissEvent> for Palette {}

impl Focusable for Palette {
    fn focus_handle(&self, cx: &App) -> FocusHandle {
        self.field.focus_handle(cx)
    }
}

impl Render for Palette {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = Theme::of(cx).clone();
        let empty = self.query(cx).is_none();
        let heading = |title: &'static str| {
            div()
                .px(px(8.))
                .pt(px(6.))
                .pb(px(4.))
                .text_style(TextStyle::Subheadline)
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(theme.text_faint)
                .child(title)
                .into_any_element()
        };
        let mut rows: Vec<AnyElement> = Vec::new();
        let mut section = None;
        for (ix, pick) in self.shown(cx).into_iter().enumerate() {
            let title = match (pick, empty) {
                (Pick::Command(_), _) if !self.pages.is_empty() => "",
                (Pick::Command(_), _) => "Commands",
                (Pick::Hit(_), true) => "Recent",
                (Pick::Hit(_), false) => "Entries",
            };
            if section != Some(title) {
                section = Some(title);
                if !title.is_empty() {
                    rows.push(heading(title));
                }
            }
            rows.push(match pick {
                Pick::Command(command) => self.command_row(ix, command, cx),
                Pick::Hit(hit) => self.hit_row(ix, hit, cx),
            });
        }
        let preview = self.link_preview(window, cx);
        let note = match (rows.is_empty(), self.searching, empty) {
            (false, ..) => None,
            (true, true, _) => Some("Searching…"),
            (true, false, true) => Some("Nothing yet"),
            (true, false, false) => Some("No matches"),
        };
        div()
            .id("search-scrim")
            // Whatever is under the scrim takes no pointer, the wheel
            // included.
            .occlude()
            .absolute()
            .inset_0()
            .flex()
            .flex_col()
            .items_center()
            .pt(px(96.))
            .bg(theme.scrim())
            .child(bezel::ui::cover::cover())
            .on_click(cx.listener(|_, _, _, cx| cx.emit(DismissEvent)))
            .child(
                div()
                    .id("search-palette")
                    .w(px(if preview.is_some() { 720. } else { 560. }))
                    .max_h(px(440.))
                    .flex()
                    .flex_col()
                    .rounded(px(Theme::panel_radius()))
                    .border_1()
                    .border_color(theme.border)
                    .bg(theme.surface)
                    .overflow_hidden()
                    .on_click(|_, _, cx| cx.stop_propagation())
                    .on_action(cx.listener(Self::select_next))
                    .on_action(cx.listener(Self::select_prev))
                    .on_action(cx.listener(Self::open_selected))
                    .on_action(cx.listener(Self::apply))
                    .on_action(cx.listener(Self::next_filter))
                    .on_action(cx.listener(Self::prev_filter))
                    .on_action(cx.listener(Self::back))
                    .capture_action(cx.listener(Self::backspace))
                    .child(
                        div()
                            .flex_none()
                            .flex()
                            .flex_row()
                            .items_center()
                            .gap(px(8.))
                            .px(px(14.))
                            .py(px(10.))
                            .border_b_1()
                            .border_color(theme.border)
                            .child(
                                icons::icon(icons::text::Search)
                                    .size(px(16.))
                                    .text_color(theme.text_faint),
                            )
                            .child(div().flex_1().min_w_0().child(self.field.clone())),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_h_0()
                            .flex()
                            .flex_row()
                            .child(
                                div()
                                    .id("search-hits")
                                    .flex_1()
                                    .min_h_0()
                                    .map(|el| {
                                        bezel::ui::scroll::scrolls(
                                            el,
                                            bezel::ui::scroll::Axes::Vertical,
                                        )
                                    })
                                    .track_scroll(&self.scroll)
                                    .p(px(6.))
                                    .flex()
                                    .flex_col()
                                    .children(rows)
                                    .children(note.map(|note| {
                                        div()
                                            .px(px(8.))
                                            .py(px(10.))
                                            .text_style(TextStyle::Subheadline)
                                            .text_color(theme.text_faint)
                                            .child(note)
                                    }))
                                    .min_w_0(),
                            )
                            .children(preview),
                    )
                    .child(self.palette_footer(cx))
                    .when(self.linking.is_none(), |palette| {
                        palette.child(
                            div()
                                .id("apply-workspace-search")
                                .px(px(14.))
                                .py(px(8.))
                                .border_t_1()
                                .border_color(theme.border)
                                .text_style(TextStyle::Subheadline)
                                .text_color(if empty { theme.text_faint } else { theme.text })
                                .when(!empty, |el| {
                                    el.cursor_pointer().hover(|el| el.bg(theme.element_hover))
                                })
                                .child(keymap::platform(
                                    "Apply to workspace  ⌘↵",
                                    "Apply to workspace  Ctrl+Enter",
                                ))
                                .on_click(cx.listener(|this, _, window, cx| {
                                    this.apply(&ApplySearch, window, cx)
                                })),
                        )
                    }),
            )
    }
}

#[cfg(test)]
#[path = "../../../tests/unit/search_palette.rs"]
mod tests;

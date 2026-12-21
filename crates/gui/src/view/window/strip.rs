//! The window's strip: a tab for each entry and space the window holds, the
//! room at its ends that the window's corner controls stand in — see
//! [`crate::view::window::chrome`].

use crate::{
    model::{
        session::Status,
        workspace::{Showing, Slot, Workspace},
    },
    view::{
        kit::{
            icon, layout,
            menu::{self, MenuHost},
            rename::{Rename, Renaming},
            status,
            watch::Watch,
        },
        pane::arrangement,
        sidebar::{Group, Row},
        window::{
            chrome,
            entry::Host,
            reach::InWindow,
            root::{self, Cydonia},
        },
    },
};
use bezel::{
    gpui::{
        self, Context, Entity, MouseButton, SharedString, WeakEntity, Window, div, prelude::*, px,
    },
    theme::Theme,
    ui::{
        context_menu::{ContextMenu, Place},
        icons,
        menu::Item,
        surface::Control,
        tabs,
    },
};
use std::collections::HashMap;

/// Between the controls in the strip.
const BAR_GAP: f32 = 2.;

/// Which of the strip's menus is up.
#[derive(Clone, PartialEq, Eq)]
pub(crate) enum StripMenu {
    /// A tab, right-pressed: its entry's own menu, or its space's.
    Tab(Slot),
}

/// The window's strip. Drawn `.cached(...)`: it observes the workspace, and
/// the window pushes it where it stands — see [`Strip::seat`].
pub(crate) struct Strip {
    workspace: Entity<Workspace>,
    root: WeakEntity<Cydonia>,
    reorder: tabs::Reorder<Slot>,
    menu: ContextMenu<Self, StripMenu>,
    /// The name field, on the tab of the space it renames.
    rename: Rename,
    sidebar_open: bool,
    /// Every open session, observed for its status.
    sessions: Watch,
    /// Each session's status as the tabs were last drawn.
    statuses: HashMap<u64, Status>,
}

impl Strip {
    pub(crate) fn new(
        workspace: Entity<Workspace>,
        root: WeakEntity<Cydonia>,
        cx: &mut Context<Self>,
    ) -> Self {
        cx.observe(&workspace, |_, _, cx| cx.notify()).detach();
        let rename = Rename::new(workspace.clone(), |this: &mut Self| &mut this.rename, cx);
        Self {
            workspace,
            root,
            reorder: tabs::Reorder::new(),
            menu: ContextMenu::default(),
            rename,
            sidebar_open: true,
            sessions: Watch::default(),
            statuses: HashMap::new(),
        }
    }

    /// Whether the sidebar stands at the window's top left beside the strip.
    pub(crate) fn seat(&mut self, sidebar_open: bool, cx: &mut Context<Self>) {
        if self.sidebar_open != sidebar_open {
            self.sidebar_open = sidebar_open;
            cx.notify();
        }
    }

    /// Put the name field on the tab of the space `id`.
    fn rename_space(&mut self, id: String, window: &mut Window, cx: &mut Context<Self>) {
        self.rename.start(Renaming::Space(id), window, cx);
        cx.notify();
    }

    /// The rows of `slot`'s menu: its entry's own, or the row renaming its
    /// space.
    fn slot_rows(
        slot: Slot,
    ) -> impl FnOnce(&mut Cydonia, &mut Window, &mut Context<Cydonia>) -> Vec<(Item, menu::Act<Cydonia>)>
    {
        move |root, _, cx| match slot {
            Slot::Entry(member) => root
                .member_toolbar(&member, cx)
                .and_then(|toolbar| toolbar.entry)
                .map(|entry| {
                    root.entry_rows(Host::Tab(member.clone()), &entry.row, entry.archived, cx)
                })
                .unwrap_or_default(),
            Slot::Space { space } => vec![menu::row::<Cydonia>(
                Item::action("Rename").with_icon(icons::text::SquarePen),
                move |root, window, cx| {
                    let id = space.clone();
                    root.strip
                        .update(cx, |strip, cx| strip.rename_space(id, window, cx));
                },
            )],
            Slot::Library {} => Vec::new(),
        }
    }

    /// One tab: its kind's mark and its name. A right press opens its menu: an
    /// entry's own menu, or a space's. An entry's reads in italic while it is
    /// the preview.
    fn tab(
        &self,
        slot: &Slot,
        front: bool,
        theme: &Theme,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Control {
        let workspace = self.workspace.read(cx);
        let renaming = matches!(
            (slot, &self.rename.what),
            (Slot::Space { space }, Some(Renaming::Space(at))) if at == space
        );
        // `mark` stands in the icon's place while a session is not idle.
        let (key, label, menu, mark) = match slot {
            Slot::Entry(member) => {
                let toolbar = self
                    .root
                    .upgrade()
                    .and_then(|root| root.read(cx).member_toolbar(member, cx));
                // A number is a project's own, and the strip can hold entries
                // of several — so the tab says which project it is counted in.
                let project = workspace
                    .member_project(member)
                    .and_then(|at| workspace.projects.get(at))
                    .map(|open| open.name.clone())
                    .unwrap_or_default();
                let title = toolbar
                    .as_ref()
                    .filter(|_| !renaming)
                    .map(|toolbar| toolbar.title.clone())
                    .unwrap_or_default();
                let mut label =
                    tabs::Label::new(title).with_icon(icon::entry_icon(member, workspace, cx));
                // A number is the badge rather than part of the name: the name
                // truncates and the reference has to survive that.
                if let Some(number) = toolbar
                    .as_ref()
                    .and_then(|toolbar| toolbar.number.as_ref())
                    .filter(|_| !renaming)
                {
                    label = label.with_badge(number.reference(Some(&project), None).to_string());
                }
                let menu = toolbar.is_some_and(|toolbar| toolbar.entry.is_some());
                let mark = match workspace.showing_of(member, cx) {
                    Some((_, Showing::Session(id))) => {
                        workspace.session(id, cx).and_then(status::Mark::of)
                    }
                    _ => None,
                };
                (arrangement::key_of(member), label, menu, mark)
            }
            Slot::Space { space } => {
                let name = match renaming {
                    true => String::new(),
                    false => workspace
                        .space_by_id(space)
                        .map(|space| space.label().to_owned())
                        .unwrap_or_default(),
                };
                let key = SharedString::from(format!("space::{space}"));
                let close =
                    tabs::close(theme, key.clone(), tabs::Close::OnHover).on_click(cx.listener({
                        let space = space.clone();
                        move |this, _, window, cx| {
                            cx.stop_propagation();
                            let space = Row::Group(Group::Space(space.clone()));
                            this.defer_window(window, cx, move |root, window, cx| {
                                root.delete_entry(&space, window, cx)
                            });
                        }
                    }));
                (
                    key,
                    layout::tab_label(
                        tabs::Label::new(name)
                            .with_icon(icons::layout::LayoutDashboard)
                            .with_close(close),
                        workspace.settings.appearance.floating,
                    ),
                    true,
                    status::Mark::of_most_pressing(workspace.space_sessions(space, cx)),
                )
            }
            Slot::Library {} => (
                SharedString::from("library"),
                tabs::Label::new("Library").with_icon(icons::text::LibraryBig),
                false,
                None,
            ),
        };
        let preview = slot.entry().is_some() && slot.entry() == workspace.preview_tab();
        let label = match mark {
            Some(mark) => label.with_lead(mark.draw(cx)),
            None => label,
        };
        let state = match front {
            true => tabs::State::Focused,
            false => tabs::State::Resting,
        };
        let el = tabs::tab(theme, key.clone(), label, state)
            .occlude()
            .when(preview, |tab| tab.italic())
            .on_click(cx.listener({
                let shown = slot.clone();
                move |this, click: &gpui::ClickEvent, window, cx| {
                    // A second press keeps a preview tab.
                    if click.click_count() > 1
                        && let Some(member) = shown.entry()
                    {
                        let member = member.clone();
                        this.workspace
                            .update(cx, |workspace, cx| workspace.keep_tab(&member, cx));
                    }
                    let shown = shown.clone();
                    this.defer_window(window, cx, move |root, window, cx| {
                        root.show_slot(&shown, window, cx)
                    });
                }
            }));
        let el = match menu {
            true => {
                let menu_key = StripMenu::Tab(slot.clone());
                el.on_mouse_down(
                    MouseButton::Right,
                    cx.listener({
                        let (menu_key, slot) = (menu_key.clone(), slot.clone());
                        move |this, press: &gpui::MouseDownEvent, window, cx| {
                            this.window_menu(
                                |this| &mut this.menu,
                                menu_key.clone(),
                                Place::At(press.position),
                                Self::slot_rows(slot.clone()),
                                None,
                                window,
                                cx,
                            );
                        }
                    }),
                )
                .children(self.menu_here(
                    &menu_key,
                    "strip-tab-menu-card",
                    window,
                    cx,
                ))
            }
            false => el,
        };
        el.children(renaming.then(|| self.rename.field.clone()))
    }
}

impl MenuHost for Strip {
    type Key = StripMenu;

    fn menu(&self) -> &ContextMenu<Self, StripMenu> {
        &self.menu
    }

    fn menu_mut(&mut self) -> &mut ContextMenu<Self, StripMenu> {
        &mut self.menu
    }
}

impl InWindow for Strip {
    fn root(&self) -> &WeakEntity<Cydonia> {
        &self.root
    }
}

impl Render for Strip {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let chats = self.workspace.read(cx).chat_entities();
        let mut sessions = std::mem::take(&mut self.sessions);
        sessions.set_in(&chats, window, cx, |this, chat, _, cx| {
            let (id, now) = (chat.read(cx).id, chat.read(cx).status());
            if this.statuses.insert(id, now) != Some(now) {
                cx.notify();
            }
        });
        self.sessions = sessions;
        let theme = Theme::of(cx).clone();
        let workspace = self.workspace.read(cx);
        let strip: Vec<Slot> = workspace.strip().to_vec();
        let front = workspace.front_slot().cloned();
        let floating = workspace.settings.appearance.floating;
        let global = workspace.settings.appearance.global_tabs();
        let tall = workspace.settings.appearance.tall_band();
        let tracked = global && !strip.is_empty();
        // The window's top left is the sidebar's while it is open.
        let corners = chrome::Corners {
            left: !self.sidebar_open,
            right: true,
            tall,
        };
        // The row runs edge to edge; its tabs start where the cards below do.
        let lead = corners.lead(
            match (floating, self.sidebar_open) {
                (true, true) => 0.,
                (true, false) => root::card_gap(floating),
                // Flat, as far in as the band leaves above and below.
                (false, _) => (chrome::top_height(tall) - tabs::TRACK_HEIGHT) / 2.,
            },
            window,
            cx,
        );
        let grip = match self.root.upgrade() {
            Some(root) => chrome::grip("strip-grip", &root.read(cx).drag, window),
            None => div().into_any_element(),
        };
        let tabs: Vec<_> = strip
            .iter()
            .map(|slot| {
                let el = self.tab(slot, Some(slot) == front.as_ref(), &theme, window, cx);
                (slot.clone(), el)
            })
            .collect();
        let mut model = tabs::Strip::new();
        for slot in &strip {
            model.open(slot.clone());
        }
        if let Some(front) = &front {
            model.activate(front);
        }
        chrome::top_band(tall)
            .id("window-strip")
            .relative()
            .w_full()
            .gap(px(BAR_GAP))
            .pl(px(lead))
            .pr(px(corners.trail(root::BUTTON_EDGE, window, cx)))
            // Under the whole row: any of it no control stands on moves the
            // window, as a titlebar does.
            .child(div().absolute().inset_0().flex().child(grip))
            // The tabs on a track of their own, which scrolls sideways once
            // they no longer fit: the controls keep their places while it does.
            .when(tracked, |el| {
                el.child(
                    self.reorder
                        .bar("window-tabs", &model, tabs)
                        .on_track(layout::tab_track(floating))
                        .on_reorder(cx.listener(move |this, moved: &tabs::Move, _, cx| {
                            if let (Some(moving), Some(to)) =
                                (strip.get(moved.from).cloned(), strip.get(moved.to).cloned())
                            {
                                this.workspace.update(cx, |workspace, cx| {
                                    workspace.reorder_slot(&moving, &to, cx)
                                });
                            }
                        })),
                )
            })
            .when(!tracked, |el| el.child(div().flex_1()))
    }
}

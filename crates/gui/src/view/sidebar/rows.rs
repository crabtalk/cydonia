//! The sidebar's lines: a section's heading, a project's or a space's heading,
//! an entry, an agent, an app, the archive's divider, and the rows above and
//! below the list.

use super::{
    BUTTON_SIZE, DETAIL_LINE, EXTENDED_PAD, Group, Heading, MenuRows, PINNED_BLEED, ROW_GAP,
    ROW_HEIGHT, ROW_PILL, Row, SessionRow, Shape, Sidebar, SidebarMenu, TITLE_LINE, key_of, row,
    row_frame, row_label, tint,
};
#[cfg(unix)]
use crate::model::machines;
use crate::{
    model::{
        project::{Machine, ProjectId},
        session::{SessionId, Status},
        state,
        workspace::{Opening, Showing, Workspace},
    },
    view::{
        keymap::{self, Command},
        kit::{
            icon::{self, TeamMark as _},
            menu::{self, Act, MenuHost},
            new::{self, New},
            rename::Renaming,
            stamp, status, text,
        },
        library::Shelf,
        modals::palette::{Filter, ToggleSearch},
        search::Search,
        window::{
            reach::InWindow as _,
            root::{self, Cydonia, EditAgent, OpenProject},
        },
    },
};
use artifact::session::mode::Mode;
use bezel::{
    agent::{Face, avatar::Motion, mascot},
    gpui::{
        self, AnyElement, App, Context, Div, ElementId, Empty, FontWeight, MouseButton,
        SharedString, Stateful, Window, div, prelude::*, px,
    },
    motion::{Fade, Painter},
    theme::{Selection, TextStyle, Theme, Typeset},
    ui::{
        context_menu::Place as MenuPlace,
        icons::{self, Icon},
        menu::Item,
        multi_select, popover, surface,
        tooltip::{Tooltip, TooltipExt as _},
        widgets::{ButtonStyle, Buttons, Content, ICON_GLYPH, Layout},
    },
};
#[cfg(unix)]
use cupola::client::{host::HostId, session::Status as Connection};
use protocol::agent::Creation;
use std::{rc::Rc, time::Duration};

/// What a busy agent's blob is drawn on, claimed while its row is drawn — see
/// [`crate::view::kit::orb`].
const BLOB_FPS: f32 = 15.;
const BLOB_LEASE: Duration = Duration::from_millis(300);
/// The servers' glyph beside the gear's: Lucide's server fills its box and the
/// gear does not, and at 13 against 16 the two read one size (design #423).
const SERVER_GLYPH: f32 = ICON_GLYPH * 13. / 16.;

/// A line of an extended row under its name: small, muted, cut to one line.
fn detail(text: String, theme: &Theme) -> Div {
    detail_style(div(), theme).min_w_0().truncate().child(text)
}

/// The type of the text under an extended row's name.
fn detail_style(el: Div, theme: &Theme) -> Div {
    el.text_style(TextStyle::Caption)
        .line_height(px(DETAIL_LINE))
        .text_color(theme.text_muted)
}

impl Sidebar {
    /// One line, built when the list scrolls it into view. The box around it is
    /// what holds the pitch: the row inside paints the wash, and the pixel
    /// either side of it is the gap between two.
    pub(super) fn sidebar_row(
        &self,
        row: &Row,
        shape: Shape,
        lifted: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let inner = match row {
            Row::Group(group) => self.group_head(group.clone(), false, lifted, window, cx),
            Row::Entry { .. } => self.entry_row(row, shape, lifted, window, cx),
            Row::App(id) => self.app_row(row, id, lifted, cx),
            Row::Agent(id) => self.agent_row(row, id, shape, lifted, window, cx),
            Row::Heading(heading) => self.heading_row(*heading, window, cx),
        };
        let entry = !matches!(
            row,
            Row::Group(Group::Project(_) | Group::App(_)) | Row::Agent(_) | Row::Heading(_)
        );
        let pinned = row.pinned(self.workspace.read(cx), cx);
        let pitch = shape.pitch();
        let key = key_of(row);
        div()
            .id(SharedString::from(format!("sidebar-hover-{key}")))
            .debug_selector(move || format!("sidebar-row-{key}"))
            .when(entry, |el| {
                el.on_hover(cx.listener({
                    let row = row.clone();
                    move |this, hovered: &bool, _, cx| {
                        this.hover(SidebarMenu::Entry(row.clone()), *hovered, cx);
                    }
                }))
                // Every kind of row from one place, and the menu drawn here
                // rather than under whatever the row ends in: a right press
                // lands wherever the pointer is, and the trigger it opens from
                // is the row.
                .relative()
                .on_mouse_down(
                    MouseButton::Right,
                    cx.listener({
                        let row = row.clone();
                        move |this, press: &gpui::MouseDownEvent, window, cx| {
                            let row = row.clone();
                            this.toggle_menu(
                                SidebarMenu::Entry(row.clone()),
                                MenuPlace::At(press.position),
                                move |this, _, cx| Self::through(this.entry_rows(&row, cx)),
                                window,
                                cx,
                            );
                        }
                    }),
                )
                .children(
                    (!pinned)
                        .then(|| self.entry_menu(&SidebarMenu::Entry(row.clone()), window, cx))
                        .flatten(),
                )
            })
            .h(px(pitch))
            .py(px(1.))
            .child(inner)
    }

    /// A project's or a space's heading: a press folds it. A space opens from
    /// the entries under it, and its heading is never lit — the lit row is the
    /// entry in the focused pane, see [`super::Lit::light`].
    ///
    /// `pinned` is the copy [`Sidebar::pinned_head`] holds at the top of the
    /// list. It gives up the pill for the column's full width, and takes the
    /// glass the floating cluster below it is cut from — a heading with rows
    /// running under it has to be read against whatever is passing.
    pub(super) fn group_head(
        &self,
        group: Group,
        pinned: bool,
        lifted: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        if pinned {
            let sidebar = cx.entity();
            let id = SharedString::from(format!("pinned-{}", key_of(&Row::Group(group.clone()))));
            return surface::popover(id, 0., move |_, window, cx| {
                sidebar.update(cx, |this, cx| {
                    this.group_head_content(group, pinned, lifted, window, cx)
                })
            })
            .into_any_element();
        }
        self.group_head_content(group, pinned, lifted, window, cx)
    }

    fn group_head_content(
        &self,
        group: Group,
        pinned: bool,
        lifted: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let theme = Theme::of(cx).clone();
        let trail = self.trail(cx);
        let workspace = self.workspace.read(cx);
        let mut picture = None;
        #[cfg_attr(not(unix), allow(unused_mut))]
        let (name, folded, mut marks): (String, bool, (Icon, Icon)) = match &group {
            Group::Project(path) => match workspace
                .project_ix(*path)
                .and_then(|ix| workspace.projects.get(ix))
            {
                Some(project) => (
                    project.name.clone(),
                    !project.expanded,
                    (icons::files::FolderOpen.into(), icons::files::Folder.into()),
                ),
                None => return Empty.into_any_element(),
            },
            Group::Space(id) => match workspace.space_by_id(id) {
                Some(space) => (
                    space.label().to_owned(),
                    workspace.space_folded(&space.id),
                    (
                        icons::layout::LayoutFreeform.into(),
                        icons::layout::LayoutDashboard.into(),
                    ),
                ),
                None => return Empty.into_any_element(),
            },
            Group::Team(id) => match workspace.team(id) {
                Some(team) => (
                    team.name.clone(),
                    workspace.team_folded(id),
                    (team.mark(), team.mark()),
                ),
                None => return Empty.into_any_element(),
            },
            Group::App(server) => match workspace.served(server) {
                Some(app) => {
                    let mark = icon::kind_icon(artifact::kind::Kind::App);
                    picture = app.icon.clone();
                    (
                        app.title.clone(),
                        workspace.app_folded(server),
                        (mark.clone(), mark),
                    )
                }
                None => return Empty.into_any_element(),
            },
        };
        let folded = folded && self.search.read(cx).query().is_none();
        // A space's mark is its most pressing session's, while one is not
        // idle. A remote project's is a server, crossed out while it is not
        // connected, its connection named where the pointer rests on it.
        let status = match &group {
            Group::Space(id) => {
                status::Mark::of_most_pressing(self.workspace.read(cx).space_sessions(id, cx))
            }
            Group::Project(_) | Group::Team(_) | Group::App(_) => None,
        };
        #[cfg_attr(not(unix), allow(unused_mut))]
        let mut said: Option<String> = None;
        #[cfg(unix)]
        if let Group::Project(project) = &group
            && let Machine::Saved(id) = self.workspace.read(cx).machine_of(*project)
            && let Some(server) = machines::of(cx).and_then(|machines| {
                machines
                    .read(cx)
                    .listed()
                    .into_iter()
                    .find(|machine| machine.id == id)
            })
        {
            let mark: Icon = match server.status {
                Connection::Connected => icons::development::Server.into(),
                _ => icons::development::ServerOff.into(),
            };
            marks = (mark.clone(), mark);
            let place = server.place.as_ref().unwrap_or(&server.name);
            said = Some(match &server.failure {
                Some(failure) => format!("{} · {place}: {failure}", server.label()),
                None => format!("{} · {place}", server.label()),
            });
        }
        let key = key_of(&Row::Group(group.clone()));
        let (menu, add) = match &group {
            Group::Project(project) => (
                SidebarMenu::Project(*project),
                Some(SidebarMenu::Add(*project)),
            ),
            Group::Space(_) | Group::Team(_) | Group::App(_) => {
                (SidebarMenu::Entry(Row::Group(group.clone())), None)
            }
        };
        // The buttons stay on show while either one's menu is open. They are
        // revealed by the row's hover, and the pointer leaves the row the
        // moment it reaches the card — which took the `+` away from under a
        // menu standing open beside it.
        let held = self.menu_open(&menu) || add.as_ref().is_some_and(|add| self.menu_open(add));
        let reveal = (!held).then_some("group-head");
        let renaming = self.rename.what.is_some()
            && self.rename.what == Renaming::of(&Row::Group(group.clone()));
        let team = matches!(group, Group::Team(_) | Group::App(_));
        let label = match renaming {
            true => self.rename.field.clone().into_any_element(),
            false => div()
                .when(!team, |el| el.flex_1())
                .min_w_0()
                .truncate()
                .text_style(TextStyle::Callout)
                .font_weight(FontWeight::MEDIUM)
                .line_height(px(18.))
                .child(name)
                .into_any_element(),
        };
        let menu_rows: MenuRows = match &group {
            Group::Project(project) => {
                let project = *project;
                Rc::new(move |this, cx| this.project_rows(project, cx))
            }
            Group::Space(_) | Group::Team(_) | Group::App(_) => {
                let row = Row::Group(group.clone());
                Rc::new(move |this, cx| this.entry_rows(&row, cx))
            }
        };
        let head = div()
            .id(SharedString::from(format!("group-{key}")))
            .group("group-head")
            .on_hover(cx.listener({
                let menu = menu.clone();
                move |this, hovered: &bool, _, cx| {
                    this.hover(menu.clone(), *hovered, cx);
                }
            }))
            // Pinned it runs edge to edge, and past the band it shows in at
            // the top and the bottom — see [`PINNED_BLEED`]. The label and the
            // buttons keep the x the pill's own margin and padding put them at.
            //
            // The right side is an entry row's, so the buttons end where a
            // row's do; the left is 2 short of it, which the fold button's
            // own padding makes up, so its mark stands over the rows' marks.
            .when(pinned, |el| {
                el.absolute()
                    .top(px(-PINNED_BLEED))
                    .left_0()
                    .right_0()
                    .h(px(ROW_HEIGHT + 2. * PINNED_BLEED))
                    .pl(px(root::SIDEBAR_GUTTER + 6.))
                    .pr(px(trail + root::SIDEBAR_GUTTER))
            })
            .when(!pinned, |el| {
                el.relative()
                    .ml(px(root::SIDEBAR_GUTTER))
                    .mr(px(trail))
                    .pl(px(6.))
                    .pr(px(root::SIDEBAR_GUTTER))
                    .h(px(ROW_PILL))
                    .rounded(px(Shape::Line.radius()))
            })
            .when(lifted, |el| el.m_0())
            .flex()
            .flex_row()
            .items_center()
            .gap(px(6.))
            .cursor_pointer()
            // On the head, not the label: a name's colour is fixed when its
            // text is laid out, and only this div is stateful enough to carry
            // the hover that far.
            .text_color(theme.text_muted)
            .hover(|el| el.text_color(theme.text))
            .child(
                theme
                    .ghost(SharedString::from(format!("group-fold-{key}")))
                    .flex_none()
                    .p(px(2.))
                    .child(match (status, picture) {
                        (_, Some(picture)) => icon::picture(picture).into_any_element(),
                        (Some(status), None) => div()
                            .size(px(14.))
                            .flex()
                            .items_center()
                            .justify_center()
                            .child(status.draw(cx))
                            .into_any_element(),
                        (None, None) => icons::icon(match folded {
                            false => marks.0,
                            true => marks.1,
                        })
                        .size(px(14.))
                        .text_color(theme.text_muted)
                        .group_hover("group-head", |el| el.text_color(theme.text))
                        .into_any_element(),
                    })
                    .when_some(said, |el, said| {
                        el.with_tooltip(move |window, cx| Tooltip::text(said.clone(), window, cx))
                    })
                    .on_click(cx.listener({
                        let group = group.clone();
                        move |this, _, window, cx| {
                            cx.stop_propagation();
                            this.fold_group(&group, window, cx);
                        }
                    })),
            )
            .child(label)
            .when(team && !renaming, |el| {
                el.child(
                    div()
                        .flex_none()
                        .invisible()
                        .group_hover("group-head", |el| el.visible())
                        .child(theme.disclosure(!folded).text_color(theme.text_muted)),
                )
                .child(div().flex_1())
            })
            .children(match &group {
                Group::Project(project) => self.label_filter_chip(*project, cx),
                Group::Space(_) | Group::Team(_) | Group::App(_) => None,
            })
            // Ahead of the `+`, which is the one that gets pressed: sorting
            // and the rest are settled once and left alone.
            // An app has no menu.
            .when(!matches!(group, Group::App(_)), |el| {
                el.child(
                    self.menu_button(
                        SharedString::from(format!("group-menu-{key}")),
                        reveal,
                        icons::layout::Ellipsis,
                        menu.clone(),
                        MenuPlace::Below,
                        menu_rows.clone(),
                        cx,
                    )
                    // On the trigger, not the row: the card pins to the bottom
                    // left of whatever it is mounted on, and from the row it hangs
                    // off the far side of the sidebar rather than under the `···`.
                    // A space's is drawn by the row around it — see
                    // [`Self::sidebar_row`].
                    .children(match &group {
                        Group::Project(project) => self.project_menu(*project, window, cx),
                        Group::Space(_) | Group::Team(_) | Group::App(_) => None,
                    }),
                )
            })
            .children(match &group {
                Group::Project(project) => Some(
                    self.menu_button(
                        SharedString::from(format!("group-add-{key}")),
                        reveal,
                        icons::math::Plus,
                        SidebarMenu::Add(*project),
                        MenuPlace::Below,
                        Rc::new({
                            let project = *project;
                            move |this, cx| this.add_rows(project, cx)
                        }),
                        cx,
                    )
                    .children(self.add_menu(*project, window, cx)),
                ),
                Group::Space(_) | Group::Team(_) | Group::App(_) => None,
            })
            // A press on the copy is a press on where it came from: the list
            // goes back to the heading it is standing in for, rather than
            // folding away what you are reading. Its own mark still folds —
            // that press stops before it reaches here.
            .on_click(cx.listener({
                let group = group.clone();
                move |this, _, window, cx| match pinned {
                    true => this.scroll_to_group(&group, cx),
                    false => this.fold_group(&group, window, cx),
                }
            }));
        // A project's menu opens on the press rather than the click, so the
        // note has to be here too — read stale, a right press would swallow.
        // A space's opens from the row around it, as an entry's does.
        let head = match &group {
            Group::Project(project) => self
                .menu_trigger(head, SidebarMenu::Project(*project), cx)
                .on_mouse_down(
                    MouseButton::Right,
                    cx.listener({
                        let project = *project;
                        move |this, press: &gpui::MouseDownEvent, window, cx| {
                            this.toggle_menu(
                                SidebarMenu::Project(project),
                                MenuPlace::At(press.position),
                                move |this, _, cx| Self::through(this.project_rows(project, cx)),
                                window,
                                cx,
                            );
                        }
                    }),
                ),
            Group::Space(_) | Group::Team(_) | Group::App(_) => head,
        };
        head.into_any_element()
    }

    /// An agent: its blob, its name, its `+` and its `···`. A press shows its
    /// latest session, or starts one. Lit while one of its sessions is the
    /// focused tab. The blob is busy while one of its sessions has a turn in
    /// flight or a prompt open.
    fn agent_row(
        &self,
        entry: &Row,
        id: &str,
        shape: Shape,
        lifted: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let theme = Theme::of(cx).clone();
        let trail = self.trail(cx);
        let workspace = self.workspace.read(cx);
        let title = matches!(shape, Shape::Extended { detail: true })
            .then(|| workspace.latest_title(id, cx))
            .flatten();
        let Some(identity) = workspace.identity(id) else {
            return Empty.into_any_element();
        };
        let sessions = workspace.identity_sessions(id, cx);
        let busy = sessions
            .iter()
            .filter(|chat| matches!(chat.status(), Status::Working | Status::Asking))
            .map(|chat| chat.elapsed().unwrap_or_default())
            .max();
        let face = Face::from(identity.avatar.0).motion(match busy {
            Some(_) => Motion::BUSY,
            None => Motion::ALIVE,
        });
        // With its sessions listed, the session's own row is the lit one.
        let selected = !self.lit.library
            && !workspace.agent_open(id)
            && self.lit.focused.as_ref().is_some_and(|focused| {
                sessions.iter().any(|chat| {
                    workspace
                        .member_of_session(SessionId::local(chat.id), cx)
                        .as_ref()
                        == Some(focused)
                })
            });
        let name = identity.name.clone();
        let t = match busy {
            Some(since) if !cx.reduce_motion() => {
                Painter::of(cx).lease(BLOB_FPS, BLOB_LEASE, cx);
                since.as_secs_f32()
            }
            _ => 0.,
        };
        let tint = tint(selected, false, &theme);
        let key = key_of(entry);
        let menu = SidebarMenu::Agent(id.to_owned());
        let launch = SidebarMenu::Launch(id.to_owned());
        // The buttons stay on show while either one's menu is open, as a
        // heading's do.
        let held = self.menu_open(&menu) || self.menu_open(&launch);
        let reveal = (!held).then_some("agent-row");
        let renaming = matches!(&self.rename.what, Some(Renaming::Agent(at)) if at == id);
        let label = match renaming {
            true => self.rename.field.clone().into_any_element(),
            false => row_label(name, tint),
        };
        let more = {
            let rows = id.to_owned();
            self.menu_button(
                SharedString::from(format!("agent-menu-button-{key}")),
                reveal,
                icons::layout::Ellipsis,
                menu.clone(),
                MenuPlace::Below,
                Rc::new(move |this, cx| this.agent_menu_rows(&rows, cx)),
                cx,
            )
            .children(self.menu_here(
                &menu,
                SharedString::from(format!("agent-menu-{id}")),
                window,
                cx,
            ))
        };
        let add = {
            let id = id.to_owned();

            let choose = self
                .workspace
                .read(cx)
                .identity(&id)
                .is_some_and(|agent| agent.creation == Creation::Choose);
            let button_id = SharedString::from(format!("agent-add-{key}"));
            let button = if choose {
                self.menu_button(
                    button_id,
                    reveal,
                    icons::math::Plus,
                    SidebarMenu::Launch(id.clone()),
                    MenuPlace::Below,
                    Rc::new({
                        let id = id.clone();
                        move |_, _| {
                            [("GUI", Mode::Gui), ("Terminal", Mode::Terminal)]
                                .into_iter()
                                .map(|(label, mode)| {
                                    let id = id.clone();
                                    menu::row(
                                        Item::action(label),
                                        move |root: &mut Cydonia, window, cx| {
                                            root.new_session_as(
                                                Machine::Local,
                                                &id,
                                                Some(mode),
                                                window,
                                                cx,
                                            )
                                        },
                                    )
                                })
                                .collect()
                        }
                    }),
                    cx,
                )
            } else {
                menu::button(
                    button_id,
                    icons::math::Plus,
                    match reveal {
                        Some(group) => menu::Reveal::Group(group),
                        None => menu::Reveal::Always,
                    },
                    false,
                    cx,
                )
                .on_click(cx.listener({
                    let id = id.clone();
                    move |this, _, window, cx| {
                        cx.stop_propagation();
                        let id = id.clone();
                        this.defer_window(window, cx, move |root, window, cx| {
                            root.new_session_as(Machine::Local, &id, None, window, cx)
                        });
                    }
                }))
            };
            button
                .with_tooltip(|window, cx| Tooltip::text("New session", window, cx))
                .children(self.menu_here(
                    &SidebarMenu::Launch(id.clone()),
                    SharedString::from(format!("agent-launch-{id}")),
                    window,
                    cx,
                ))
        };
        let open = id.to_owned();
        let frame = row(
            SharedString::from(key.clone()),
            "agent-row",
            Selection::new(selected, self.emphasized),
            lifted,
            self.list(cx).indent_of(entry),
            trail,
            &theme,
        );
        let mark = div().size(px(14.)).flex_none().child(mascot(&face, t));
        let frame = match shape {
            Shape::Line => frame.child(mark).child(label).child(more).child(add),
            // Laid out as an extended entry row is, its second line the
            // latest session's title.
            Shape::Extended { detail: has_detail } => frame
                .h(px(shape.pill()))
                .rounded(px(shape.radius()))
                .py(px(EXTENDED_PAD))
                .flex_col()
                .items_start()
                .when(!has_detail, |el| el.justify_center())
                .gap_0()
                .child(
                    div()
                        .w_full()
                        .h(px(TITLE_LINE))
                        .flex()
                        .flex_row()
                        .items_center()
                        .gap(px(ROW_GAP))
                        .child(mark)
                        .child(label)
                        .child(more)
                        .child(add),
                )
                .when_some(title, |frame, title| {
                    frame.child(
                        div()
                            .w_full()
                            .h(px(DETAIL_LINE))
                            .flex()
                            .items_center()
                            .child(detail(title, &theme).flex_1()),
                    )
                }),
        };
        let row = frame.on_click(cx.listener(move |this, _, window, cx| {
            let open = open.clone();
            this.defer_window(window, cx, move |root, window, cx| {
                root.open_agent(Machine::Local, &open, window, cx)
            });
        }));
        let id = id.to_owned();
        self.menu_trigger(row, menu, cx)
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(move |this, press: &gpui::MouseDownEvent, window, cx| {
                    let id = id.clone();
                    this.toggle_menu(
                        SidebarMenu::Agent(id.clone()),
                        MenuPlace::At(press.position),
                        move |this, _, cx| Self::through(this.agent_menu_rows(&id, cx)),
                        window,
                        cx,
                    );
                }),
            )
            .into_any_element()
    }

    /// What the sidebar needs of a session, read when its row comes on screen.
    fn session_of(&self, project: usize, id: u64, cx: &App) -> Option<SessionRow> {
        let workspace = self.workspace.read(cx);
        let chat = workspace.projects.get(project)?.session(id, cx)?;
        Some(SessionRow {
            id: chat.id,
            icon: workspace.agent_icon(&chat.entry.name),
            status: status::Mark::of(chat),
        })
    }

    /// One entry: its mark, its name, and the button at its end. A press
    /// opens it.
    fn entry_row(
        &self,
        entry: &Row,
        shape: Shape,
        lifted: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let Row::Entry { showing, .. } = entry else {
            return Empty.into_any_element();
        };
        let theme = Theme::of(cx).clone();
        let trail = self.trail(cx);
        let workspace = self.workspace.read(cx);
        let Some((project, ix)) = entry.located(workspace) else {
            return Empty.into_any_element();
        };
        let light = self.lit.light(entry, workspace, cx);
        let selected = light.selected();
        let facts = workspace.projects[project].facts_at(showing.kind(), ix, cx);
        let preview = matches!(shape, Shape::Extended { detail: true })
            .then(|| workspace.projects[project].preview_at(showing.kind(), ix, cx));
        let archived = facts.archived;
        let tint = light.tint(archived, &theme);
        let glyph = |icon: Icon| {
            icons::icon(icon)
                .size(px(14.))
                .flex_none()
                .text_color(tint)
                .into_any_element()
        };
        let (id, group, mark): (ElementId, &'static str, AnyElement) = match showing {
            Showing::Session(id) => {
                let Some(session) = self.session_of(project, id.id, cx) else {
                    return Empty.into_any_element();
                };
                // The agent's own mark, in the label's colour rather than any
                // of its own: every icon the registry publishes is a
                // `currentColor` glyph, so tinting is the only colour it will
                // ever have. While it is not idle its status's mark stands in
                // its place.
                let mark = match session.status {
                    // An orb is wider than the slot it sits in, and left to
                    // spill: widening the column for it would move every label
                    // in the sidebar to make room for a row that is only
                    // sometimes working.
                    Some(status) => status.draw(cx),
                    None => match session.icon {
                        Some(icon) => icons::icon(icon)
                            .size(px(14.))
                            .text_color(tint)
                            .into_any_element(),
                        None => Empty.into_any_element(),
                    },
                };
                let mark = div()
                    .flex_none()
                    .size(px(14.))
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(mark)
                    .into_any_element();
                (("session", session.id).into(), "session-row", mark)
            }
            Showing::Board(_) => (
                SharedString::from(key_of(entry)).into(),
                "board-row",
                glyph(icons::development::SquareKanban.into()),
            ),
            Showing::Article(_) => (
                SharedString::from(key_of(entry)).into(),
                "article-row",
                glyph(icons::files::FileText.into()),
            ),
            Showing::Canvas(_) => (
                SharedString::from(key_of(entry)).into(),
                "canvas-row",
                glyph(icons::layout::PanelsTopLeft.into()),
            ),
            Showing::Design(_) => (
                SharedString::from(key_of(entry)).into(),
                "design-row",
                glyph(icons::layout::LayoutGrid.into()),
            ),
            Showing::Table(_) => (
                SharedString::from(key_of(entry)).into(),
                "table-row",
                glyph(icons::files::Table2.into()),
            ),
        };
        // An article is named at the head of its own page and a board by its
        // identity panel, so neither row is ever a field.
        let label =
            match Renaming::of(entry).is_some_and(|at| self.rename.what.as_ref() == Some(&at)) {
                true => self.rename.field.clone().into_any_element(),
                false => row_label(facts.label, tint),
            };
        let open = entry.clone();
        let button = self.trailing_button(group, entry, archived, shape != Shape::Line, window, cx);
        let frame = row(
            id,
            group,
            Selection::new(selected, self.emphasized),
            lifted,
            self.list(cx).indent_of(entry),
            trail,
            &theme,
        );
        let frame = match shape {
            Shape::Line => frame.child(mark).child(label).child(button),
            // The line under the name runs the row's whole width, from under
            // the mark: indented under the name it would be a column too
            // narrow to say anything.
            Shape::Extended { detail: has_detail } => {
                // The time and the button share one slot at the name line's
                // end, at least as wide as the button, so the name truncates at
                // the same place whichever is showing.
                let pinned = entry.pinned(self.workspace.read(cx), cx);
                // The button stays up while its menu is, after the pointer has
                // left for the card.
                let held = matches!(self.menu.key(), Some(SidebarMenu::Entry(at)) if at == entry);
                let resting = div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap(px(4.))
                    .when(pinned, |el| {
                        el.child(
                            icons::icon(icons::navigation::Pin)
                                .size(px(12.))
                                .text_color(theme.text_muted),
                        )
                    })
                    .child(detail(stamp::ago(facts.touched), &theme).text_color(tint))
                    .when(held, |el| el.invisible())
                    .group_hover(group, |el| el.invisible());
                let slot = div()
                    .relative()
                    .flex_none()
                    .min_w(px(BUTTON_SIZE))
                    .h_full()
                    .flex()
                    .items_center()
                    .justify_end()
                    .child(resting)
                    .child(
                        div()
                            .absolute()
                            .top_0()
                            .bottom_0()
                            .right_0()
                            .flex()
                            .items_center()
                            .child(button),
                    );
                let chip = |text: String, tone| {
                    theme
                        .chip(text, tone)
                        .text_style(TextStyle::Caption)
                        .line_height(px(DETAIL_LINE))
                        .flex_none()
                };
                frame
                    .h(px(shape.pill()))
                    .rounded(px(shape.radius()))
                    .py(px(EXTENDED_PAD))
                    .flex_col()
                    .items_start()
                    .when(!has_detail, |el| el.justify_center())
                    .gap_0()
                    .child(
                        div()
                            .w_full()
                            .h(px(TITLE_LINE))
                            .flex()
                            .flex_row()
                            .items_center()
                            .gap(px(ROW_GAP))
                            .child(mark)
                            .child(label)
                            .child(slot),
                    )
                    .when_some(preview, |frame, preview| {
                        frame.child(
                            div()
                                .w_full()
                                .h(px(DETAIL_LINE))
                                .flex()
                                .flex_row()
                                .items_center()
                                .gap(px(ROW_GAP))
                                .child(detail(preview, &theme).flex_1())
                                .when(!facts.labels.is_empty(), |line| {
                                    // A chip that does not fit wraps onto a
                                    // line the row hides, never cut in two.
                                    line.child(
                                        div()
                                            .min_w_0()
                                            .h(px(DETAIL_LINE))
                                            .flex()
                                            .flex_row()
                                            .flex_wrap()
                                            .items_center()
                                            .gap(px(4.))
                                            .overflow_hidden()
                                            .children(facts.labels.iter().map(|label| {
                                                chip(
                                                    label.clone(),
                                                    multi_select::tint(&theme, label),
                                                )
                                            })),
                                    )
                                }),
                        )
                    })
            }
        };
        frame
            .on_click(cx.listener(move |this, _, window, cx| {
                let open = open.clone();
                this.defer_window(window, cx, move |root, window, cx| {
                    root.open_row(&open, Opening::Preview, window, cx)
                });
            }))
            .into_any_element()
    }

    /// One page of an app's: its name, and where the app has no other, the
    /// server's icon and name. A press opens it.
    fn app_row(&self, entry: &Row, id: &str, lifted: bool, cx: &mut Context<Self>) -> AnyElement {
        let theme = Theme::of(cx).clone();
        let trail = self.trail(cx);
        let workspace = self.workspace.read(cx);
        let Some((app, page)) = workspace.app_page(id) else {
            return Empty.into_any_element();
        };
        let alone = app.pages.len() == 1;
        let label = page.screen.title.clone();
        let badge = alone.then(|| app.server.clone());
        let picture = app.icon.clone().filter(|_| alone);
        let light = self.lit.light(entry, workspace, cx);
        let tint = light.tint(false, &theme);
        let open = entry.clone();
        row(
            SharedString::from(key_of(entry)),
            "app-row",
            Selection::new(light.selected(), self.emphasized),
            lifted,
            self.list(cx).indent_of(entry),
            trail,
            &theme,
        )
        .child(match picture {
            Some(picture) => icon::picture(picture).into_any_element(),
            None => icons::icon(icon::kind_icon(artifact::kind::Kind::App))
                .size(px(14.))
                .flex_none()
                .text_color(tint)
                .into_any_element(),
        })
        .child(row_label(label, tint))
        .children(badge.map(|badge| theme.badge(badge)))
        .on_click(cx.listener(move |this, _, window, cx| {
            let open = open.clone();
            this.defer_window(window, cx, move |root, window, cx| {
                root.open_row(&open, Opening::Preview, window, cx)
            });
        }))
        .into_any_element()
    }

    /// A pin is the one state a row carries that nothing else on it shows, so
    /// it is drawn at rest rather than on hover. Under the pointer the same
    /// button becomes the `···`, and what a pinned row can have done to it is
    /// in the menu rather than behind a press that has to mean one of them.
    fn trailing_button(
        &self,
        group: &'static str,
        entry: &Row,
        archived: bool,
        extended: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let theme = Theme::of(cx).clone();
        let id = SharedString::from(format!("archive-{}", key_of(entry)));
        if entry.pinned(self.workspace.read(cx), cx) {
            let at = SidebarMenu::Entry(entry.clone());
            // The glyph alone turns over; the button is the same button either
            // way, so a press during the frame the hover is still travelling
            // opens the menu rather than falling through to the row.
            let open = self.menu_open(&at);
            let mark = match extended || open || self.hovered.as_ref() == Some(&at) {
                true => icons::layout::Ellipsis,
                false => icons::navigation::Pin,
            };
            let row = entry.clone();
            return self
                .menu_button(
                    id,
                    None,
                    mark,
                    at.clone(),
                    MenuPlace::BelowEnd,
                    Rc::new(move |this, cx| this.entry_rows(&row, cx)),
                    cx,
                )
                // An extended row draws its pin beside its time instead, and
                // the button only under the pointer.
                .when(extended && !open, |el| {
                    el.invisible().group_hover(group, |el| el.visible())
                })
                // On the trigger, so the card hangs under the `···` rather
                // than off the left edge of the row it is mounted on. A row
                // with no button of its own draws it from the wrapper, where
                // a right press is all there is to anchor to.
                .children(self.entry_menu(&at, window, cx));
        }
        let held = matches!(self.menu.key(), Some(SidebarMenu::Entry(at)) if at == entry);
        let terminal = entry.terminal_run(self.workspace.read(cx), cx);
        let entry = entry.clone();
        let (mark, label) = match (terminal, archived) {
            (true, _) => (icons::multimedia::CircleStop, "Terminate"),
            (false, true) => (icons::files::ArchiveRestore, "Unarchive"),
            (false, false) => (icons::files::Archive, "Archive"),
        };
        theme
            .icon_button(
                mark,
                ButtonStyle::Ghost,
                Some(Fade::new(Painter::of(cx), id.clone())),
            )
            .id(id)
            .flex_none()
            // Out of sight but laid out, and revealed off the row's own hover
            // group rather than [`Sidebar::hovered`].
            //
            // A group resolves inside the frame the pointer arrives on; a
            // field read at render is a frame behind, because the hover has to
            // go through the model and come back as a repaint. An element out
            // of sight registers no mouse handler either way, so that frame is
            // one in which the button cannot be pressed — and a press landing
            // in it goes to the row instead and reads as a click that did
            // nothing.
            // Held open while its row's menu is: the pointer leaves the row
            // the moment it reaches the card, and a button that collapsed
            // then would take the row's shape with it.
            .when(!held, |el| {
                el.invisible()
                    .w(px(0.))
                    .ml(px(-ROW_GAP))
                    .group_hover(group, |el| el.visible().w(px(BUTTON_SIZE)).ml(px(0.)))
            })
            // And taking no width until then. Laid out at its full size the
            // button is a column down the whole list, holding space nothing is
            // in and truncating every name by what an archive glyph would take
            // — which is only ever wanted under the pointer. The row's `gap`
            // still falls either side of a child with no width, so the margin
            // that cancels it comes back with the width.
            .overflow_hidden()
            .with_tooltip(move |window, cx| Tooltip::text(label, window, cx))
            .on_click(cx.listener(move |this, _, window, cx| {
                cx.stop_propagation();
                let entry = entry.clone();
                this.defer_window(window, cx, move |root, window, cx| {
                    root.archive_entry(&entry, !archived, window, cx);
                });
            }))
    }

    /// An entry's menu, while `at` is the one up. A right press opens it at the
    /// pointer; a button — the pin — below its own right edge.
    fn entry_menu(
        &self,
        at: &SidebarMenu,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        self.menu_here(at, "sidebar-entry-menu", window, cx)
    }

    /// A section's heading: a press folds the section, and the chevron beside
    /// the label, shown while the pointer is on the heading, says which way it
    /// stands. The projects' also holds the way to open another, shown while
    /// the pointer is on the heading.
    fn heading_row(
        &self,
        heading: Heading,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let theme = Theme::of(cx).clone();
        let trail = self.trail(cx);
        let workspace = self.workspace.read(cx);
        let folded =
            self.search.read(cx).query().is_none() && workspace.section_folded(heading.key());
        let group: &'static str = match heading {
            Heading::Projects => "projects-heading",
            Heading::Agents => "agents-heading",
            Heading::Spaces => "spaces-heading",
            Heading::Apps => "apps-heading",
        };
        // The square every `···` and `+` in this column is, in the heading's
        // ink.
        let plus = |id: &'static str| {
            theme
                .tinted_icon_button(icons::math::Plus, theme.text_faint)
                .id(id)
                .flex_none()
                .invisible()
                .group_hover(group, |el| el.visible())
        };
        let open = match heading {
            #[cfg(unix)]
            Heading::Projects => Some(
                self.menu_button(
                    "open-project",
                    Some(group),
                    icons::math::Plus,
                    SidebarMenu::Open,
                    MenuPlace::Below,
                    Rc::new(|this, cx| this.open_rows(cx)),
                    cx,
                )
                .with_tooltip(|window, cx| Tooltip::text("Open project", window, cx))
                .children(self.menu_here(
                    &SidebarMenu::Open,
                    "open-project-menu",
                    window,
                    cx,
                )),
            ),
            #[cfg(not(unix))]
            Heading::Projects => {
                let chord = keymap::label(Command::OpenProject, &workspace.settings.shortcuts, cx);
                Some(
                    plus("open-project")
                        .with_tooltip(move |window, cx| match chord.clone() {
                            Some(chord) => {
                                Tooltip::with_keystroke("Open project", chord, window, cx)
                            }
                            None => Tooltip::text("Open project", window, cx),
                        })
                        .on_click(cx.listener(|this, _, window, cx| {
                            cx.stop_propagation();
                            this.defer_window(window, cx, |root, window, cx| {
                                root.open_project_action(&OpenProject, window, cx)
                            });
                        })),
                )
            }
            // A new agent, or a new team.
            Heading::Agents => {
                let menu = SidebarMenu::NewAgent;
                let open = self.menu_open(&menu);
                let button = plus("new-agent")
                    .when(open, |el| el.visible())
                    .on_click(cx.listener(|this, _, window, cx| {
                        cx.stop_propagation();
                        this.toggle_menu(
                            SidebarMenu::NewAgent,
                            MenuPlace::Below,
                            |_, _, _| Self::through(Self::new_rows()),
                            window,
                            cx,
                        );
                    }));
                let button = match open {
                    true => button,
                    false => button
                        .with_tooltip(|window, cx| Tooltip::text("New agent or team", window, cx)),
                };
                Some(
                    self.menu_trigger(button, menu.clone(), cx)
                        .children(self.menu_here(&menu, "new-agent-menu", window, cx)),
                )
            }
            Heading::Apps => Some(
                plus("add-mcp-server")
                    .with_tooltip(|window, cx| Tooltip::text("Add MCP server", window, cx))
                    .on_click(cx.listener(|this, _, window, cx| {
                        cx.stop_propagation();
                        this.defer_window(window, cx, |root, window, cx| {
                            root.ask_mcp_server(window, cx)
                        });
                    })),
            ),
            Heading::Spaces => None,
        };
        // A row's frame without its washes, the label ahead of its chevron.
        row_frame(group, group, 0, trail)
            .text_color(theme.text_faint)
            .child(
                div()
                    .flex_none()
                    .text_style(TextStyle::Callout)
                    .child(heading.label()),
            )
            .child(
                div()
                    .flex_none()
                    .invisible()
                    .group_hover(group, |el| el.visible())
                    .child(theme.disclosure(!folded).text_color(theme.text_faint)),
            )
            .child(div().flex_1())
            .children(open)
            .on_click(cx.listener(move |this, _, _, cx| {
                if this.search.read(cx).query().is_some() {
                    return;
                }
                this.workspace.update(cx, |workspace, cx| {
                    workspace.toggle_section(heading.key(), cx)
                });
            }))
            .into_any_element()
    }

    /// What the `+` makes here: a session as an agent working in the project,
    /// or a new agent in it where none does, then a row a kind.
    fn add_rows(&self, project: ProjectId, cx: &App) -> Vec<(Item, Act)> {
        let workspace = self.workspace.read(cx);
        let Some(ix) = workspace.project_ix(project) else {
            return Vec::new();
        };
        let (home, machine) = (
            workspace.projects[ix].path.clone(),
            workspace.projects[ix].machine,
        );
        let mut offered = new::offered(workspace, machine, Some(&home));
        offered.agents.retain(|(id, ..)| {
            workspace
                .identity_on(machine, id)
                .is_some_and(|identity| identity.workspace == home)
        });
        let agentless = offered.sessions && offered.agents.is_empty();
        offered.sessions &= !agentless;
        // A lone agent is a plain "New session" row, which names none.
        let lone = match offered.agents.as_slice() {
            [(id, ..)] => Some(id.clone()),
            _ => None,
        };
        let mut rows = new::rows(offered, |kind| {
            let lone = lone.clone();
            Box::new(move |this: &mut Cydonia, window, cx| match &kind {
                New::Session(id) => {
                    if let Some(id) = id.as_ref().or(lone.as_ref()) {
                        this.new_session_as(machine, id, None, window, cx)
                    }
                }
                New::Board => this.ask_new_board(ix, window, cx),
                New::Article => this.new_article(ix, window, cx),
                New::Canvas => this.new_canvas(ix, window, cx),
                New::Design => this.new_design(ix, window, cx),
                New::Table => this.new_table(ix, window, cx),
            })
        });
        if agentless {
            let new = EditAgent {
                machine,
                id: None,
                from: None,
                workspace: Some(home),
                team: None,
            };
            rows.insert(
                0,
                menu::row::<Cydonia>(
                    Item::action("New agent…").with_icon(icons::development::Bot),
                    move |root, window, cx| root.edit_agent_action(&new, window, cx),
                ),
            );
        }
        rows
    }

    /// The `+` menu of `project`, while it is up.
    fn add_menu(
        &self,
        project: ProjectId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let ix = self.workspace.read(cx).project_ix(project)?;
        let id = SharedString::from(format!("add-menu-{ix}"));
        self.menu_here(&SidebarMenu::Add(project), id, window, cx)
    }

    /// The label a project's list is narrowed to, on its heading, with a ×
    /// that lists every entry again.
    fn label_filter_chip(&self, project: ProjectId, cx: &mut Context<Self>) -> Option<AnyElement> {
        let workspace = self.workspace.read(cx);
        let ix = workspace.project_ix(project)?;
        let label = workspace.projects[ix].label.clone()?;
        let theme = Theme::of(cx).clone();
        Some(
            theme
                .tag(label)
                .self_center()
                .flex_none()
                .id(SharedString::from(format!("group-label-{ix}")))
                .cursor_pointer()
                .on_click(cx.listener(move |this, _, _, cx| {
                    cx.stop_propagation();
                    this.workspace.update(cx, |workspace, cx| {
                        workspace.set_project_label(ix, None, cx)
                    });
                }))
                .into_any_element(),
        )
    }

    /// The project menu's "Filter by label": the labels its entries carry,
    /// one at a time. Nothing for a project with none.
    fn label_filter_menu(&self, ix: usize, cx: &App) -> Option<(Item, Act)> {
        let workspace = self.workspace.read(cx);
        let counts = workspace.project_label_counts(ix, cx);
        let picked = workspace.projects.get(ix)?.label.clone();
        if counts.is_empty() && picked.is_none() {
            return None;
        }
        let pick = |label: Option<String>, item: Item| {
            menu::row::<Cydonia>(item, move |this, _, cx| {
                let label = label.clone();
                this.workspace.update(cx, |workspace, cx| {
                    workspace.set_project_label(ix, label, cx)
                });
            })
        };
        let mut rows = vec![pick(None, Item::action("None").checked(picked.is_none()))];
        rows.extend(counts.into_iter().map(|(label, count)| {
            let item = Item::action(label.clone())
                .checked(picked.as_deref() == Some(label.as_str()))
                .with_description(text::count(count, "entry", "entries"));
            pick(Some(label), item)
        }));
        Some(menu::submenu(
            "Filter by label",
            icons::text::ListFilter,
            rows,
        ))
    }

    /// What a press on the heading opens. Removing closes the tab — the
    /// directory and everything in it stays where it is.
    fn project_rows(&self, project: ProjectId, cx: &App) -> Vec<(Item, Act)> {
        let workspace = self.workspace.read(cx);
        let Some(ix) = workspace.project_ix(project) else {
            return Vec::new();
        };
        let sort = workspace.sort_of(ix);
        let by = |label: &'static str, mode: state::Sort| {
            menu::row::<Cydonia>(
                Item::action(label).checked(sort == mode),
                move |this, _, cx| {
                    this.workspace
                        .update(cx, |workspace, cx| workspace.set_sort(ix, mode, cx));
                },
            )
        };
        let mut rows = vec![menu::submenu(
            "Sort by",
            icons::text::ArrowDownAZ,
            vec![
                by("Name", state::Sort::Name),
                by("Last modified", state::Sort::Touched),
                // Last, and named for what it is: the other two are
                // orders nobody arranged, and this is the one that is.
                by("Manual", state::Sort::Manual),
            ],
        )];
        rows.extend(self.label_filter_menu(ix, cx));
        rows.push(menu::row::<Cydonia>(
            Item::action("Show archived").with_icon(icons::files::Archive),
            move |this, window, cx| this.open_library(Shelf::archived_in(project), window, cx),
        ));
        if workspace.machine_of(project) == Machine::Local {
            rows.extend(menu::on_disk(workspace.path_of(project).to_path_buf()));
        }
        if workspace.machine_of(project) != Machine::Local && workspace.settings.features.sessions {
            rows.push(Self::agents_menu(workspace, project));
        }
        #[cfg(unix)]
        if let Machine::Saved(id) = workspace.machine_of(project) {
            rows.extend(Self::connection_rows(id, cx));
        }
        rows.push(menu::row::<Cydonia>(
            Item::action("Remove project").with_icon(icons::files::FolderMinus),
            move |this, _, cx| this.close_project(ix, cx),
        ));
        rows
    }

    /// A remote project's agents, each opening its editor, and a new one: the
    /// Agents section lists this machine's alone.
    fn agents_menu(workspace: &Workspace, project: ProjectId) -> (Item, Act) {
        let (machine, home) = (workspace.machine_of(project), workspace.path_of(project));
        let edit = |id: Option<String>| {
            let edit = EditAgent {
                machine,
                id,
                from: None,
                workspace: Some(home.to_path_buf()),
                team: None,
            };
            move |root: &mut Cydonia, window: &mut Window, cx: &mut Context<Cydonia>| {
                root.edit_agent_action(&edit, window, cx)
            }
        };
        let held = workspace
            .listed_on(machine)
            .into_iter()
            .filter(|identity| identity.workspace == home)
            .map(|identity| {
                let icon = workspace
                    .identity_icon(machine, identity)
                    .unwrap_or_else(|| icons::development::Bot.into());
                menu::row::<Cydonia>(
                    Item::action(format!("Edit {}…", identity.name)).with_icon(icon),
                    edit(Some(identity.id.clone())),
                )
            })
            .collect();
        let new = vec![menu::row::<Cydonia>(
            Item::action("New agent…").with_icon(icons::math::Plus),
            edit(None),
        )];
        menu::submenu(
            "Agents",
            icons::development::Bot,
            menu::sections([held, new]),
        )
    }

    /// What the `+` on the Agents heading makes: an agent, in no team, or a
    /// team, whose name field opens on its row.
    fn new_rows() -> Vec<(Item, Act<Cydonia>)> {
        vec![
            menu::row::<Cydonia>(
                Item::action("New agent…").with_icon(icons::development::Bot),
                |root, window, cx| {
                    let new = EditAgent {
                        machine: Machine::Local,
                        id: None,
                        from: None,
                        workspace: None,
                        team: None,
                    };
                    root.edit_agent_action(&new, window, cx)
                },
            ),
            menu::row::<Cydonia>(
                Item::action("New team").with_icon(icons::account::Users),
                |root, window, cx| root.edit_team(None, window, cx),
            ),
        ]
    }

    /// What a team's `···` holds.
    pub(super) fn team_rows(&self, id: &str) -> Vec<(Item, Act<Cydonia>)> {
        let (new, edit, delete) = (id.to_owned(), id.to_owned(), id.to_owned());
        vec![
            menu::row::<Cydonia>(
                Item::action("New agent…").with_icon(icons::development::Bot),
                move |root, window, cx| {
                    let edit = EditAgent {
                        machine: Machine::Local,
                        id: None,
                        from: None,
                        workspace: None,
                        team: Some(new.clone()),
                    };
                    root.edit_agent_action(&edit, window, cx)
                },
            ),
            menu::row::<Cydonia>(
                Item::action("Edit team…").with_icon(icons::text::SquarePen),
                move |root, window, cx| root.edit_team(Some(edit.clone()), window, cx),
            ),
            menu::row::<Cydonia>(
                Item::action("Delete team").with_icon(icons::files::Trash),
                move |root, _, cx| {
                    root.workspace
                        .update(cx, |workspace, cx| workspace.delete_team(&delete, cx));
                },
            ),
        ]
    }

    /// What an identity's `···` holds.
    fn agent_menu_rows(&self, id: &str, cx: &App) -> Vec<(Item, Act)> {
        let workspace = self.workspace.read(cx);
        let Some(name) = workspace.identity(id).map(|identity| identity.name.clone()) else {
            return Vec::new();
        };
        let (edit, rename, remove) = (id.to_owned(), id.to_owned(), id.to_owned());
        let sessions = {
            let id = id.to_owned();
            let item = match workspace.agent_open(&id) {
                true => Item::action("Hide sessions").with_icon(icons::text::ListCollapse),
                false => Item::action("Show sessions").with_icon(icons::text::List),
            };
            menu::row::<Cydonia>(item, move |root, _, cx| {
                root.workspace
                    .update(cx, |workspace, cx| workspace.toggle_agent(&id, cx));
            })
        };
        // Every other team, and out of its own where it is in one.
        let own = workspace.team_of(id).map(|team| team.id.clone());
        let mut moves: Vec<(Item, Act<Cydonia>)> = workspace
            .teams()
            .iter()
            .filter(|team| Some(&team.id) != own.as_ref())
            .map(|team| {
                let (agent, team) = (id.to_owned(), team.id.clone());
                let name = workspace.team(&team).map(|held| held.name.clone());
                menu::row::<Cydonia>(
                    Item::action(name.unwrap_or_default()).with_icon(icons::account::Users),
                    move |root, _, cx| {
                        root.workspace.update(cx, |workspace, cx| {
                            workspace.place_agent(&agent, Some(&team), usize::MAX, cx)
                        });
                    },
                )
            })
            .collect();
        if own.is_some() {
            let agent = id.to_owned();
            moves.push(menu::row::<Cydonia>(
                Item::action("No team").with_icon(icons::account::UserMinus),
                move |root, _, cx| {
                    root.workspace.update(cx, |workspace, cx| {
                        workspace.place_agent(&agent, None, usize::MAX, cx)
                    });
                },
            ));
        }
        let mut held = vec![
            menu::row::<Cydonia>(
                Item::action("Edit agent…").with_icon(icons::development::Bot),
                move |root, window, cx| {
                    let edit = EditAgent {
                        machine: Machine::Local,
                        id: Some(edit.clone()),
                        from: None,
                        workspace: None,
                        team: None,
                    };
                    root.edit_agent_action(&edit, window, cx)
                },
            ),
            menu::row::<Cydonia>(
                Item::action("Rename").with_icon(icons::text::SquarePen),
                move |root, window, cx| {
                    let what = Renaming::Agent(rename.clone());
                    root.sidebar
                        .update(cx, |sidebar, cx| sidebar.start_rename(what, window, cx));
                },
            ),
        ];
        if !moves.is_empty() {
            held.push(menu::submenu(
                "Move to",
                icons::arrows::ArrowRightLeft,
                moves,
            ));
        }
        let remove = vec![menu::row::<Cydonia>(
            Item::action("Remove").with_icon(icons::files::Trash),
            move |root, window, cx| {
                root.ask_delete_identity(Machine::Local, remove.clone(), name.clone(), window, cx)
            },
        )];
        menu::sections([vec![sessions], held, remove])
    }

    /// What a remote project's menu does to its server: disconnect from it,
    /// or connect to it again once it is gone.
    #[cfg(unix)]
    fn connection_rows(id: HostId, cx: &App) -> Vec<(Item, Act)> {
        let Some(machines) = machines::of(cx) else {
            return Vec::new();
        };
        let gone = machines
            .read(cx)
            .listed()
            .iter()
            .find(|machine| machine.id == id)
            .is_none_or(|machine| machine.status == Connection::Disconnected);
        vec![match gone {
            true => menu::row::<Cydonia>(
                Item::action("Reconnect").with_icon(icons::development::Plug),
                move |root, window, cx| {
                    let connected = machines.update(cx, |machines, cx| machines.connect(id, cx));
                    if let Err(error) = connected {
                        root.show_error("Cannot connect".into(), format!("{error:#}"), window, cx);
                    }
                },
            ),
            false => menu::row::<Cydonia>(
                Item::action("Disconnect").with_icon(icons::development::Unplug),
                move |_, _, cx| machines.update(cx, |machines, cx| machines.disconnect(id, cx)),
            ),
        }]
    }

    /// What the projects' `+` holds: a folder on this machine, or a
    /// connection to another.
    #[cfg(unix)]
    fn open_rows(&self, cx: &App) -> Vec<(Item, Act)> {
        let chord = keymap::label(
            Command::OpenProject,
            &self.workspace.read(cx).settings.shortcuts,
            cx,
        );
        let open = Item::action("Open").with_icon(icons::files::Folder);
        vec![
            menu::row::<Cydonia>(
                match chord {
                    Some(chord) => open.with_keystroke(chord),
                    None => open,
                },
                |root, window, cx| root.open_project_action(&OpenProject, window, cx),
            ),
            menu::row::<Cydonia>(
                Item::action("Connect").with_icon(icons::development::Plug),
                |root, window, cx| root.ask_connect(window, cx),
            ),
        ]
    }

    /// The heading's menu, while it is up: at the pointer from a right press,
    /// under the `···` from the button.
    fn project_menu(
        &self,
        project: ProjectId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let ix = self.workspace.read(cx).project_ix(project)?;
        let id = SharedString::from(format!("project-menu-{ix}"));
        self.menu_here(&SidebarMenu::Project(project), id, window, cx)
    }

    /// The row that raises the palette, or — while a query is applied — the
    /// query, how many it found, and the × that clears it.
    pub(super) fn search_row(&self, cx: &mut Context<Self>) -> AnyElement {
        let theme = Theme::of(cx).clone();
        let trail = self.trail(cx);
        let chord = keymap::label(
            Command::Search,
            &self.workspace.read(cx).settings.shortcuts,
            cx,
        );
        let raise = cx.listener(|this, _, window, cx| {
            this.defer_window(window, cx, |root, window, cx| {
                root.toggle_search(&ToggleSearch, window, cx)
            });
        });
        let search = self.search.read(cx);
        if let Some((text, filter, ready)) = search.shown() {
            let label = match filter {
                Some(kind) => format!("{text} · {}", Filter::Kind(kind).label()),
                None => text,
            };
            let count = search.rows(cx).map_or(0, |rows| rows.len());
            return row(
                "applied-search",
                "applied-search",
                Selection::None,
                false,
                0,
                trail,
                &theme,
            )
            .flex_none()
            .min_w_0()
            .mb(px(4.))
            .child(
                icons::icon(icons::text::Search)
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
                    .child(label),
            )
            .child(
                div()
                    .flex_none()
                    .text_style(TextStyle::Caption)
                    .text_color(theme.text_muted)
                    .child(match ready {
                        false => "…".to_owned(),
                        true => count.to_string(),
                    }),
            )
            .child(
                theme
                    .ghost("clear-workspace-search")
                    .debug_selector(|| "clear-workspace-search".into())
                    .flex_none()
                    .size(px(24.))
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(
                        icons::icon(icons::notifications::X)
                            .size(px(14.))
                            .text_color(theme.text_muted),
                    )
                    .on_click(cx.listener(|this, _, _, cx| {
                        cx.stop_propagation();
                        this.search.update(cx, Search::clear);
                    })),
            )
            .on_click(raise)
            .into_any_element();
        }
        row(
            "search-row",
            "search-row",
            Selection::None,
            false,
            0,
            trail,
            &theme,
        )
        .flex_none()
        .mb(px(4.))
        .child(
            icons::icon(icons::text::Search)
                .size(px(14.))
                .text_color(theme.text_muted),
        )
        .child(
            div()
                .flex_1()
                .text_style(TextStyle::Body)
                .text_color(theme.text_muted)
                .child("Search"),
        )
        .children(chord.map(|chord| popover::kbd_hint(&theme, chord)))
        .on_click(raise)
        .into_any_element()
    }

    /// The row that puts the library up, lit while it is.
    pub(super) fn library_entry(&self, cx: &mut Context<Self>) -> AnyElement {
        let theme = Theme::of(cx).clone();
        let open = self.lit.library;
        let tone = tint(open, false, &theme);
        let trail = self.trail(cx);
        row(
            "library-entry",
            "library-entry",
            Selection::new(open, self.emphasized),
            false,
            0,
            trail,
            &theme,
        )
        .flex_none()
        .mb(px(4.))
        .child(
            icons::icon(icons::text::LibraryBig)
                .size(px(14.))
                .text_color(tone),
        )
        .child(
            div()
                .flex_1()
                .text_style(TextStyle::Body)
                .text_color(tone)
                .child("Library"),
        )
        .on_click(cx.listener(|this, _, window, cx| {
            this.defer_window(window, cx, |root, window, cx| {
                root.toggle_library(window, cx)
            });
        }))
        .into_any_element()
    }

    /// The line at the foot of the column: the servers, then the gear that
    /// opens the settings window.
    pub(super) fn settings_row(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let theme = Theme::of(cx).clone();
        let chord = keymap::label(
            Command::OpenSettings,
            &self.workspace.read(cx).settings.shortcuts,
            cx,
        );
        // Inset as a row is, so the button ends where the rows' buttons end.
        div()
            .flex_none()
            .h(px(ROW_PILL))
            .ml(px(root::SIDEBAR_GUTTER))
            .mr(px(self.trail(cx)))
            .mb(px(root::SIDEBAR_GUTTER))
            .px(px(root::SIDEBAR_GUTTER))
            .flex()
            .flex_row()
            .items_center()
            .justify_end()
            .gap(px(2.))
            .children(cfg!(unix).then(|| {
                theme
                    .icon_button_at(
                        icons::development::Server,
                        SERVER_GLYPH,
                        ButtonStyle::Ghost,
                        Some(Fade::new(Painter::of(cx), "servers")),
                    )
                    .id("servers")
                    .with_tooltip(|window, cx| Tooltip::text("Servers", window, cx))
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.defer_window(window, cx, |root, window, cx| {
                            #[cfg(unix)]
                            root.ask_servers(window, cx);
                            #[cfg(not(unix))]
                            let _ = (root, window, cx);
                        });
                    }))
            }))
            .child(
                theme
                    .icon_button(
                        icons::account::Settings,
                        ButtonStyle::Ghost,
                        Some(Fade::new(Painter::of(cx), "settings")),
                    )
                    .id("settings")
                    // What it opens is said in the tooltip. The chord is read
                    // off the table the keymap was built from rather than
                    // typed beside the label: it is the reader's to move.
                    .with_tooltip(move |window, cx| match chord.clone() {
                        Some(chord) => Tooltip::with_keystroke("Settings", chord, window, cx),
                        None => Tooltip::text("Settings", window, cx),
                    })
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.defer_window(window, cx, |root, window, cx| {
                            root.open_settings(None, window, cx)
                        });
                    })),
            )
    }

    /// The one place outside settings that says a release is in hand: a line at
    /// the foot of the sidebar, over the controls, that restarts into it.
    ///
    /// Nothing shows here until a bundle is staged and verified — see
    /// [`crate::model::update`], and the Developer section for the switch that
    /// puts it on screen without one.
    pub(super) fn restart_notice(
        &self,
        cx: &mut Context<Self>,
    ) -> Option<impl IntoElement + use<>> {
        let updater = crate::model::update::of(cx)?;
        let version = updater.read(cx).ready()?;
        let theme = Theme::of(cx).clone();
        let ready = SharedString::from(format!("cydonia {version} is ready"));
        Some(
            theme
                .ghost("restart-to-update")
                .flex_none()
                .mx(px(8.))
                .mb(px(8.))
                .px(px(8.))
                .py(px(6.))
                .gap(px(6.))
                // No plate under it: `ghost` paints one on hover, and anything
                // at rest would have to be quieter than that to leave the hover
                // anything to say. What gives the line its weight is the mark,
                // which is the only accent-coloured thing in the column.
                .with_tooltip(move |window, cx| Tooltip::text(ready.clone(), window, cx))
                .child(
                    icons::icon(icons::development::CircleFadingArrowUp)
                        .size(px(13.))
                        .flex_none()
                        .text_color(theme.accent),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .truncate()
                        .text_style(TextStyle::Footnote)
                        .child("Restart to update"),
                )
                .child(theme.badge(version))
                .on_click(cx.listener(move |_, _, _, cx| {
                    updater.update(cx, |updater, cx| updater.restart(cx));
                })),
        )
    }
}

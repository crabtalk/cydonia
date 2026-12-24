//! The detail column and its floating plan, permission, and composer controls.

#[cfg(unix)]
use crate::model::machines;
use crate::{
    model::{
        host::Host,
        media::Attachment,
        project::Machine,
        session::{ChatSession, SessionId},
        workspace::{Member, Showing, Workspace},
    },
    view::{
        component::{composer, transcript},
        kit::{
            menu::{self, Menu, MenuHost as _},
            new::{self, New},
            switch::{Switch, SwitchId},
            text::ShownPath as _,
            title::Title,
        },
        pane::Edge,
        window::{
            chrome,
            root::{
                self, Cydonia, NewArticle, NewBoard, NewCanvas, NewDesign, NewSession, NewTable,
            },
        },
    },
};
use artifact::{kind::Kind, session::chat::ChatItem};
use bezel::{
    gpui::{
        self, AnyElement, App, Axis, Context, Div, DragMoveEvent, Empty, FocusHandle,
        Focusable as _, Pixels, Point, SharedString, Stateful, Window, div, prelude::*, px,
    },
    motion::{Fade, Painter},
    theme::Theme,
    ui::{
        context_menu::Place,
        floating,
        icons::{self, Icon},
        keys,
        menu::Item,
        popover,
        widgets::Content,
    },
};
use cydonia_acp::proto::{PermissionOptionKind, SessionConfigOptionValue};
use protocol::{
    session::{Choice, Command, Usage},
    sessions,
};
use std::path::PathBuf;

/// What the chat keeps for itself while the panel stands beside it.
const CHAT_MIN: f32 = 240.;

/// What the panel needs to be worth standing there at all. A diff narrower
/// than this is one nobody can read, so the column is not split below it —
/// see [`panel_beside`].
const PANEL_MIN: f32 = 280.;

/// The share of the column the panel takes before anybody drags it.
const PANEL_SHARE: f32 = 0.5;

/// The bottom panel's height before anybody drags it.
const TERMINAL_HEIGHT: f32 = 240.;

/// Separate from the sidebar's payload so its resize listener stays idle.
struct ChangesResize;

struct TerminalResize;

/// Whether there is room to stand the panel beside the chat.
///
/// Below this the panel covers the column instead — see [`Cydonia::detail`].
/// Squeezing both is the answer neither of them wants: the platform's own
/// split view collapses a sidebar at a minimum thickness rather than thinning
/// it past use, and a 200px diff is past use.
pub fn panel_beside(available: f32) -> bool {
    available >= CHAT_MIN + PANEL_MIN
}

/// How wide the panel is drawn.
///
/// `share` is the part of `available` the split was dragged to, and `None`
/// until somebody drags it, which is [`PANEL_SHARE`]. Either is kept as far as
/// the chat keeps [`CHAT_MIN`] and the panel [`PANEL_MIN`].
pub fn panel_width(share: Option<f32>, available: f32) -> f32 {
    let preferred = available * share.unwrap_or(PANEL_SHARE);
    let min = PANEL_MIN.min(available / 2.);
    let max = (available - CHAT_MIN).max(min);
    preferred.clamp(min, max)
}

fn panel_height(preferred: Option<f32>, available: f32) -> f32 {
    let preferred = preferred.unwrap_or(TERMINAL_HEIGHT);
    let min = 120.0_f32.min(available / 2.);
    preferred.clamp(min, (available - 160.).max(min))
}

/// One of the two answers a permission request comes down to, with the *once*
/// and *always* forms of it read as one.
pub struct Verdict<'a> {
    /// What the button says: the once-form's own label, whatever the checkbox
    /// is set to. Agents word the always-form as a sentence — "Yes, and allow
    /// access to repos/ and ls commands" — and a sentence is not a button.
    pub(crate) label: &'a str,
    once: &'a str,
    pub(crate) always: Option<&'a str>,
}

impl Verdict<'_> {
    /// The option id this answer sends with the checkbox in that state. An
    /// always with no form to send falls back to the once: an agent offering
    /// "allow always" and no "reject always" still has to be refusable.
    pub fn id(&self, always: bool) -> String {
        match always {
            true => self.always.unwrap_or(self.once).to_owned(),
            false => self.once.to_owned(),
        }
    }
}

/// The request as an alert — a yes, a no, and a checkbox — or `None` when it
/// is not one.
///
/// ACP's four option kinds are two answers times "for how long", which is the
/// macOS permission alert exactly. It holds only while the two sides account
/// for every option the agent sent: the count is what catches a second option
/// of a kind already taken, and a kind we do not know. Dropping something the
/// agent asked about is not ours to do, so anything else falls to the stack.
pub fn alert(options: &[Choice]) -> Option<(Verdict<'_>, Verdict<'_>)> {
    let deny = verdict(options, false)?;
    let allow = verdict(options, true)?;
    let covered = 2 + usize::from(deny.always.is_some()) + usize::from(allow.always.is_some());
    (covered == options.len()).then_some((deny, allow))
}

/// One side of the request, if the agent offered its once-form. Without one
/// there is no button to put the checkbox under.
fn verdict(options: &[Choice], allow: bool) -> Option<Verdict<'_>> {
    let (once, ever) = match allow {
        true => (
            PermissionOptionKind::AllowOnce,
            PermissionOptionKind::AllowAlways,
        ),
        false => (
            PermissionOptionKind::RejectOnce,
            PermissionOptionKind::RejectAlways,
        ),
    };
    let of = |kind: PermissionOptionKind| options.iter().find(move |o| o.kind == kind);
    let once = of(once)?;
    Some(Verdict {
        label: &once.name,
        once: &once.id,
        always: of(ever).map(|option| option.id.as_str()),
    })
}

/// What is left to do where there is no agent to reach — the line under
/// [`agent_missing`]. `agent` is the one the session was opened on, and
/// nothing where a session was asked for and never opened; `others` is whether
/// `settings.toml` names any agent at all.
///
/// Three states with three ways out, and the shortest is worth saying. A
/// session whose own agent has gone while another is still here is the only
/// thing stranded, and opening one on that agent beats a download. Alone, it
/// is the install. Asked for on a machine with nothing on it, there is no
/// session yet to be stranded and the install is the whole of it.
pub fn adrift(agent: Option<&str>, others: bool) -> &'static str {
    match (agent, others) {
        (Some(_), true) => "Open a session on an agent that is, or install this one again.",
        (Some(_), false) => "No other agent is installed either.",
        (None, _) => "Install one to open a session here.",
    }
}

/// The title over it: which agent is missing, or that none is here at all — a
/// session asked for on a machine with nothing installed has no agent to name.
pub fn agent_missing(agent: Option<&str>) -> String {
    match agent {
        Some(agent) => format!("{agent} is not installed"),
        None => "No agent installed".to_owned(),
    }
}

impl Cydonia {
    /// Where the window's shell opens, and the machine it is on: under a
    /// space, the project the first pane is in; the session's working
    /// directory when a chat is in front — its worktree, where it has one —
    /// and the project's otherwise.
    ///
    /// Asked again for each tab, not once for the panel: the panel outlives
    /// whatever was in front when it was opened.
    pub(crate) fn shell_cwd(&self, cx: &App) -> Option<(Machine, PathBuf)> {
        let workspace = self.workspace.read(cx);
        if let Some(space) = workspace.active_space() {
            return space.entries().into_iter().find_map(|pane| {
                let project = *pane.project()?;
                Some((
                    workspace.machine_of(project),
                    workspace.path_of(project).to_path_buf(),
                ))
            });
        }
        if self.showing(cx) == Some(Kind::Session)
            && let Some(chat) = workspace.active_session(cx)
        {
            return Some((chat.session.machine, chat.cwd.clone()));
        }
        let project = workspace.active_project()?;
        Some((project.machine, project.path.clone()))
    }

    pub(crate) fn show_terminal(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.terminal.is_none() {
            let Some((machine, cwd)) = self.shell_cwd(cx) else {
                return;
            };
            let this = cx.weak_entity();
            let panel = cx.new(|cx| {
                super::component::terminal::TerminalPanel::new(
                    self.workspace.downgrade(),
                    (machine, &cwd),
                    move |cx| this.upgrade()?.read(cx).shell_cwd(cx),
                    window,
                    cx,
                )
            });
            // The last tab closing takes the panel with it: an empty bottom
            // panel is a band of nothing with a `+` in it.
            cx.subscribe_in(
                &panel,
                window,
                |this, _, _: &super::component::terminal::Empty, window, cx| {
                    if this.terminal.take().is_some_and(|(visible, _)| visible) {
                        this.focus_after_terminal(window, cx);
                    }
                    cx.notify();
                },
            )
            .detach();
            self.terminal = Some((false, panel));
        }
        let Some((visible, panel)) = self.terminal.as_mut() else {
            return;
        };
        *visible = true;
        let panel = panel.clone();
        window.focus(&panel.focus_handle(cx), cx);
        cx.notify();
    }

    pub(crate) fn toggle_terminal(
        &mut self,
        _: &root::ToggleTerminal,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some((visible, _)) = self.terminal.as_mut()
            && *visible
        {
            *visible = false;
            self.focus_after_terminal(window, cx);
            cx.notify();
        } else {
            self.show_terminal(window, cx);
        }
    }

    /// Where the focus lands when the panel goes down. The composer is the
    /// chat's, and a pane without one takes the window's own handle — leaving
    /// it on the shut panel is leaving it nowhere.
    fn focus_after_terminal(&self, window: &mut Window, cx: &mut Context<Self>) {
        let composer = self
            .composer_focus_handle(cx)
            .filter(|_| self.showing(cx) == Some(Kind::Session));
        window.focus(composer.as_ref().unwrap_or(&self.focus), cx);
    }

    pub fn composer_focus_handle(&self, cx: &App) -> Option<FocusHandle> {
        Some(self.leaf()?.read(cx).input_focus(cx))
    }

    fn submit(
        &mut self,
        id: SessionId,
        text: String,
        attachments: Vec<crate::model::media::Attachment>,
        cx: &mut Context<Self>,
    ) {
        self.workspace
            .update(cx, |workspace, cx| match attachments.is_empty() {
                true => workspace.send(id, text, cx),
                false => workspace.send_attached(id, text, &attachments, cx),
            });
        // On the newest line, whatever was being read a moment ago — see
        // [`transcript::State::follow_tail`].
        for view in self.session_views(id, cx) {
            view.read(cx).state.follow_tail();
        }
    }

    /// Put `text` in the composers on session `id`, ahead of what is typed
    /// there, or in its draft where none is.
    pub(crate) fn begin_message(
        &mut self,
        id: SessionId,
        text: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let composers: Vec<_> = self
            .leaves
            .iter()
            .map(|pane| pane.read(cx).composer.clone())
            .chain(self.session_cards.get(&id).cloned())
            .filter(|composer| composer.read(cx).session() == Some(id))
            .collect();
        let Some(first) = composers.first() else {
            self.workspace
                .update(cx, |workspace, cx| workspace.set_draft(id, text, cx));
            return;
        };
        window.focus(&first.focus_handle(cx), cx);
        for composer in composers {
            composer.update(cx, |composer, cx| composer.restore(text.clone(), cx));
        }
    }

    /// What a press in a composer pointed at `session` asks for — the pane's
    /// and an article card's alike.
    pub(crate) fn composer_event(
        &mut self,
        session: Option<SessionId>,
        event: &composer::ComposerEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        use composer::ComposerEvent;
        match event {
            ComposerEvent::Draft(id, draft) => {
                self.workspace.update(cx, |workspace, cx| {
                    workspace.set_draft(*id, draft.clone(), cx)
                });
            }
            ComposerEvent::Attachments(id, attachments) => {
                if let Some(chat) = self.workspace.read(cx).session_entity(*id).cloned() {
                    chat.update(cx, |chat, cx| {
                        chat.attachments = attachments.clone();
                        cx.notify();
                    });
                }
            }
            ComposerEvent::Terminal => self.show_terminal(window, cx),
            ComposerEvent::Changes => self.show_changes(window, cx),
            ComposerEvent::Files => self.show_files(window, cx),
            _ => {
                let Some(id) = session else {
                    return;
                };
                match event {
                    ComposerEvent::Submit(text, attachments) => {
                        self.submit(id, text.clone(), attachments.clone(), cx)
                    }
                    ComposerEvent::Cancel => {
                        Host::call(cx, id.machine, sessions::Request::cancel { session: id.id })
                            .detach()
                    }
                    ComposerEvent::Reconnect => self
                        .workspace
                        .update(cx, |workspace, cx| workspace.wake_session(id, cx)),
                    ComposerEvent::Switch(switch, value) => self.switch(id, switch, value, cx),
                    _ => {}
                }
            }
        }
    }

    /// What the composer needs from the session it is pointed at: the agent's
    /// name, its commands, whether a turn is in flight, and the agents it can
    /// be swapped for.
    pub(crate) fn sync_composer(&mut self, cx: &mut Context<Self>) {
        let workspace = self.workspace.read(cx);
        let arranged = workspace.active_space().is_some();
        let agents = composer_agents(workspace);
        // The session each tab is on.
        let pointed: Vec<Pointing> = self
            .leaves
            .iter()
            .map(|pane| {
                let id = workspace
                    .showing_of(&pane.read(cx).entry, cx)
                    .and_then(|(_, showing)| match showing {
                        Showing::Session(id) => Some(id),
                        _ => None,
                    });
                Pointing::of(
                    id.and_then(|id| workspace.session(id, cx)),
                    workspace,
                    &agents,
                    cx,
                )
            })
            .collect();
        // Read out before writing: the composers are updated through `cx`,
        // which the workspace is borrowed from.
        let tabs = workspace.settings.features.panel;
        for (pane, point) in self.leaves.clone().iter().zip(pointed) {
            let composer = pane.read(cx).composer.clone();
            composer.update(cx, |composer, cx| {
                composer.set_tools(!arranged, cx);
                composer.set_panel_tabs(tabs, cx);
                point.apply(composer, cx);
            });
        }
        self.sync_session_cards(cx);
    }

    /// The card the library or the launch view stands in, the library's title
    /// row over it or in it as a pane's is — see [`Title::on_chrome`].
    fn lone_card(
        &mut self,
        library: Option<gpui::Entity<crate::view::library::Library>>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let floating = self.workspace.read(cx).settings.appearance.floating;
        let raised = library
            .as_ref()
            .is_some_and(|library| library.read(cx).focus_watch.within());
        let body = match library.clone() {
            Some(library) => library
                .cached(
                    gpui::StyleRefinement::default()
                        .flex_1()
                        .min_h_0()
                        .flex()
                        .flex_col(),
                )
                .into_any_element(),
            None => self.launch(window, cx),
        };
        // The library's drawer, under the band like the body. A pane draws its
        // own.
        let drawer = match library {
            Some(_) => self.drawer_layer(None, window, cx),
            None => Vec::new(),
        };
        let heading = library.is_some().then(|| {
            let top = self.titles_on_top(cx);
            Title {
                edge: Edge {
                    top,
                    lights: top && !self.sidebar_open,
                    toggle: top && self.changes.is_none(),
                },
                floating,
                focused: raised,
            }
        });
        let on_chrome = heading.is_some_and(Title::on_chrome);
        let title = heading.map(|heading| self.library_title(heading, window, cx));
        let (over, inside) = match on_chrome {
            true => (title, None),
            false => (None, title),
        };
        let card = match floating && !raised {
            true => bezel::ui::window::resting(cx),
            false => bezel::ui::window::content(floating, cx),
        }
        .flex_1()
        .min_h_0()
        .min_w_0()
        .relative()
        .flex()
        .flex_col()
        .capture_any_mouse_down(cx.listener(|this, _, _, _| this.pressed_pane = None))
        .children(inside)
        .child(
            div()
                .flex_1()
                .min_h_0()
                .flex()
                .flex_col()
                .overflow_hidden()
                .child(body),
        )
        .when(!drawer.is_empty(), |card| {
            card.child(div().absolute().inset_0().children(drawer))
        });
        div()
            .flex_1()
            .min_h_0()
            .min_w_0()
            .flex()
            .flex_col()
            .children(over)
            .child(card)
    }

    pub(crate) fn detail(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let theme = Theme::of(cx).clone();
        let floating = self.workspace.read(cx).settings.appearance.floating;
        // The library stands in for every pane, framed as the launch view is:
        // one card under the window's band, the drawer a card opens in, and no
        // composer.
        let library = self.library.clone().filter(|_| self.library_shown(cx));
        let panes = match library {
            Some(_) => None,
            None => self.panes(window, cx),
        };
        // The window's top row, over every column the panel's included: the
        // strip over a tab, the library's included, and the band over the
        // launch view. Floating, it is on the chrome over the cards. Edge to
        // edge either way: its ends are the window's, as the lights are. None
        // where the title rows are it — see [`Cydonia::sync_edges`].
        let on_top = self.titles_on_top(cx);
        let global = self.workspace.read(cx).settings.appearance.global_tabs();
        let height = chrome::top_height(self.workspace.read(cx).settings.appearance.tall_band());
        let strip = panes.is_some() || (library.is_some() && global);
        let top = (!on_top).then(|| {
            div()
                .flex_none()
                .relative()
                .h(px(height))
                .when(!floating, |top| {
                    top.bg(bezel::ui::window::content_fill(false, &theme))
                })
                .child(match strip {
                    true => self
                        .strip
                        .clone()
                        .cached(gpui::StyleRefinement::default().w_full().h(px(height)))
                        .into_any_element(),
                    false => self.window_band(window, cx),
                })
                // Flat, a rule parts the band from the panes.
                .when(!floating, |top| {
                    top.child(
                        div()
                            .absolute()
                            .left_0()
                            .right_0()
                            .bottom_0()
                            .h(px(1.))
                            .bg(theme.border),
                    )
                })
        });
        let main = match (library, panes) {
            // The entry or the space in front.
            (_, Some(panes)) => match floating {
                true => div(),
                false => bezel::ui::window::content(false, cx),
            }
            .flex_1()
            .min_h_0()
            .min_w_0()
            .relative()
            .flex()
            .flex_col()
            .child(panes),
            (library, None) => self.lone_card(library, window, cx),
        };
        // The one panel the window has, under whatever is showing: a space's
        // panes included, which is what the right panel cannot do.
        let terminal =
            self.terminal
                .as_ref()
                .filter(|(visible, _)| *visible)
                .map(|(_, terminal)| {
                    let raised = terminal.read(cx).focus_watch.within();
                    (gpui::AnyView::from(terminal.clone()), raised)
                });
        let changes = self.changes.clone();
        let available = f32::from(window.viewport_size().width)
            - if self.sidebar_open {
                self.sidebar_width
            } else {
                0.
            };
        let available = available.max(0.);
        // Beside the chat, or over it in a window too narrow to hold both.
        let beside = panel_beside(available);
        let width = panel_width(self.changes_share, available);
        let height = panel_height(
            self.terminal_height,
            f32::from(window.viewport_size().height),
        );
        let panels = div()
            .id("session-panels")
            .relative()
            .flex_1()
            .min_w_0()
            .min_h_0()
            .flex()
            .flex_col()
            .gap(px(root::card_gap(floating)))
            .on_drag_move(
                cx.listener(|this, event: &DragMoveEvent<TerminalResize>, _, cx| {
                    let gap = root::card_gap(this.workspace.read(cx).settings.appearance.floating);
                    this.terminal_height = Some(panel_height(
                        Some(f32::from(event.bounds.bottom() - event.event.position.y) - gap / 2.),
                        f32::from(event.bounds.size.height),
                    ));
                    this.save_panel_layout_settled(cx);
                    cx.notify();
                }),
            )
            .child(
                div()
                    .id("session-detail")
                    .relative()
                    .flex_1()
                    .min_h_0()
                    .flex()
                    .flex_row()
                    .gap(px(root::card_gap(floating)))
                    .on_drag_move(cx.listener(
                        |this, event: &DragMoveEvent<ChangesResize>, _, cx| {
                            let available = f32::from(event.bounds.size.width);
                            let gap = root::card_gap(
                                this.workspace.read(cx).settings.appearance.floating,
                            );
                            let dragged =
                                f32::from(event.bounds.right() - event.event.position.x) - gap / 2.;
                            if available > 0. {
                                this.changes_share = Some(
                                    panel_width(Some(dragged / available), available) / available,
                                );
                            }
                            this.save_panel_layout_settled(cx);
                            cx.notify();
                        },
                    ))
                    .child(main)
                    .children(changes.clone().filter(|_| beside).map(|panel| {
                        match floating {
                            true => div(),
                            false => bezel::ui::window::content(false, cx),
                        }
                        .relative()
                        .w(px(width))
                        .min_w_0()
                        .flex_none()
                        .flex()
                        .flex_col()
                        .child(panel)
                    }))
                    // Over the chat rather than beside it. The chat stays in
                    // the tree behind it, so what it was scrolled to and what
                    // was typed into it are still there when the window is
                    // widened again — and the panel is laid on the content's
                    // own fill, so nothing reads through.
                    .children(changes.clone().filter(|_| !beside).map(|panel| {
                        div()
                            .absolute()
                            .inset_0()
                            .flex()
                            .flex_col()
                            .bg(bezel::ui::window::content_fill(floating, &theme))
                            .child(panel)
                    }))
                    // No split to drag when there is nothing beside anything.
                    .when(changes.is_some() && beside, |row| {
                        row.child(
                            crate::view::component::divider::seam(
                                &theme,
                                Axis::Horizontal,
                                floating,
                            )
                            .id("changes-split")
                            .absolute()
                            .top_0()
                            .right(px(width + root::card_gap(floating) / 2.
                                - crate::view::component::divider::HIT / 2.))
                            .on_drag(ChangesResize, |_, _, _, cx| cx.new(|_| Empty)),
                        )
                    }),
            )
            .children(terminal.clone().map(|(terminal, raised)| {
                match floating && !raised {
                    true => bezel::ui::window::resting(cx),
                    false => bezel::ui::window::content(floating, cx),
                }
                .h(px(height))
                .flex_none()
                .child(terminal)
            }))
            .when(terminal.is_some(), |column| {
                column.child(
                    crate::view::component::divider::seam(&theme, Axis::Vertical, floating)
                        .id("terminal-split")
                        .absolute()
                        .left_0()
                        .bottom(px(height + root::card_gap(floating) / 2.
                            - crate::view::component::divider::HIT / 2.))
                        .on_drag(TerminalResize, |_, _, _, cx| cx.new(|_| Empty)),
                )
            });
        // Floating, the column stands the cards off the window's sides and
        // bottom; the band above leaves its own room.
        div()
            .flex_1()
            .min_w_0()
            .min_h_0()
            .flex()
            .flex_col()
            .children(top)
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .min_h_0()
                    .flex()
                    .flex_col()
                    // The sidebar's column holds the gap on its side.
                    .when(!self.sidebar_open, |column| {
                        column.pl(px(root::card_gap(floating)))
                    })
                    .pr(px(root::card_gap(floating)))
                    .pb(px(root::card_gap(floating)))
                    .child(panels),
            )
            .into_any_element()
    }
}

/// A session pane's drop target while a file is dragged over it: a wash over
/// the whole pane, composer included. Drawn last; it takes no drop itself.
pub(crate) fn drop_wash(theme: &Theme) -> Div {
    let wash = theme.drop_target;
    div()
        .absolute()
        .inset_0()
        .drag_over::<gpui::ExternalPaths>(move |style, _, _, _| style.bg(wash))
}

/// The agents a composer's mark is drawn from, in settings order.
pub(crate) fn composer_agents(workspace: &Workspace) -> Vec<composer::Agent> {
    workspace
        .settings
        .agents
        .iter()
        .map(|entry| composer::Agent {
            name: entry.name.clone().into(),
            icon: workspace.agent_icon(&entry.name),
        })
        .collect()
}

/// What a composer shows of the session it is pointed at, read out of the
/// workspace before any composer is written.
pub(crate) struct Pointing {
    session: Option<SessionId>,
    draft: String,
    attachments: Vec<Attachment>,
    placeholder: String,
    commands: Vec<Command>,
    /// The `/` commands last sent to the session's agent.
    sent: Vec<String>,
    streaming: bool,
    last_asked: Option<String>,
    activity: Option<composer::Activity>,
    agents: Vec<composer::Agent>,
    current: Option<usize>,
    switches: Vec<Switch>,
    usage: Option<Usage>,
}

impl Pointing {
    pub(crate) fn of(
        chat: Option<&ChatSession>,
        workspace: &Workspace,
        agents: &[composer::Agent],
        cx: &App,
    ) -> Self {
        // Usage belongs to the agent process rather than to the transcript, so
        // a session read back off disk shows none until it reconnects.
        let live = chat.filter(|chat| chat.live());
        Self {
            session: chat.map(|chat| chat.session),
            draft: chat.map(|chat| chat.draft.clone()).unwrap_or_default(),
            attachments: chat
                .map(|chat| chat.attachments.clone())
                .unwrap_or_default(),
            placeholder: chat.map_or_else(
                || "message the agent…".to_owned(),
                |chat| format!("message {}…", chat.entry.name),
            ),
            commands: chat.map(|chat| chat.commands.clone()).unwrap_or_default(),
            sent: chat
                .map(|chat| workspace.sent_commands(&chat.entry.name).to_vec())
                .unwrap_or_default(),
            streaming: chat.is_some_and(|chat| chat.streaming),
            last_asked: chat.and_then(|chat| {
                chat.items.iter().rev().find_map(|item| match item {
                    ChatItem::User(text) => Some(text.clone()),
                    _ => None,
                })
            }),
            activity: chat.and_then(|chat| {
                let unreached = match chat.session.machine {
                    Machine::Saved(id) if !chat.reached => {
                        #[cfg(unix)]
                        let name = machines::of(cx).and_then(|machines| machines.read(cx).name(id));
                        #[cfg(not(unix))]
                        let name = {
                            let _ = id;
                            None
                        };
                        Some(name.unwrap_or_else(|| "The machine".to_owned()))
                    }
                    _ => None,
                };
                composer::Activity::of(chat, unreached)
            }),
            agents: agents.to_vec(),
            current: chat.and_then(|chat| {
                agents
                    .iter()
                    .position(|agent| agent.name == chat.entry.name)
            }),
            switches: chat.map_or_else(Vec::new, |chat| {
                Switch::of(&Host::offering(cx, chat.session))
            }),
            usage: live.and_then(|chat| chat.usage),
        }
    }

    pub(crate) fn apply(
        self,
        composer: &mut composer::Composer,
        cx: &mut Context<composer::Composer>,
    ) {
        composer.set_session(self.session, &self.draft, &self.attachments, cx);
        composer.set_placeholder(&self.placeholder, cx);
        composer.set_commands(&self.commands, &self.sent, cx);
        composer.set_streaming(self.streaming, cx);
        composer.set_last_asked(self.last_asked);
        composer.set_activity(self.activity, cx);
        composer.set_agents(&self.agents, self.current, cx);
        composer.set_switches(&self.switches, cx);
        composer.set_usage(self.usage, cx);
    }
}

/// Where the composer floats, and where anything standing in for it goes: out
/// of flow at the column's foot, held to the composer's own width so the two
/// land on the same edges.
pub(crate) fn footer(
    inner: impl IntoElement,
    height: Option<std::rc::Rc<std::cell::Cell<bezel::gpui::Pixels>>>,
) -> impl IntoElement {
    div()
        .absolute()
        .bottom(px(root::COMPOSER_BOTTOM))
        .left_0()
        .right_0()
        .flex()
        .justify_center()
        .child(
            // A layer, not a box: the band floats over the stream, and what it
            // covers is its own — see [`floating::layer`].
            floating::layer("composer-band")
                .w_full()
                .max_w(px(root::COMPOSER_COLUMN))
                .px(px(root::COMPOSER_MARGIN))
                .relative()
                .child(inner)
                .child(
                    bezel::gpui::canvas(
                        move |bounds, window, _| {
                            if let Some(height) = &height
                                && (height.replace(bounds.size.height) - bounds.size.height).abs()
                                    > px(0.5)
                            {
                                // Prepaint is mid-draw, where `refresh` is
                                // dropped. The transcript reading this height
                                // is drawn by the view this canvas is in.
                                window.request_animation_frame();
                            }
                        },
                        |_, _, _, _| {},
                    )
                    .absolute()
                    .size_full(),
                ),
        )
}

/// The invitation's rows as one block: stretched to the widest so every row's
/// hover rect is the same width and every glyph lands on the same edge, and
/// held off the line above it — `empty_state` centres its children, which
/// would otherwise centre each row on its own width. The rows sit a menu's
/// 2px apart rather than further: they are padded press targets, and spacing
/// them like paragraphs would read as three separate invitations.
fn make_list(rows: impl IntoIterator<Item = AnyElement>) -> impl IntoElement {
    div()
        .mt(px(22.))
        .flex()
        .flex_col()
        .items_stretch()
        .gap(px(2.))
        .children(rows)
}

impl Cydonia {
    /// The front door, and what stands where a pane would be if one were
    /// showing: a project to open, or the first entry to make in the one that
    /// already is.
    pub(crate) fn launch(&self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        match self.workspace.read(cx).active_project().is_some() {
            true => self.nothing_open(window, cx),
            false => self.no_project(cx),
        }
    }

    /// The agents a new session can run on, from the front door's session
    /// row.
    fn launch_rows(&mut self, _: &mut Window, cx: &mut Context<Self>) -> Vec<(Item, menu::Act)> {
        let workspace = self.workspace.read(cx);
        let active = workspace.active_project();
        let machine = active.map_or(Machine::Local, |project| project.machine);
        let home = active.map(|project| project.path.as_path());
        new::offered(workspace, machine, home)
            .agents
            .into_iter()
            .map(|(id, name, icon)| {
                menu::row::<Self>(
                    Item::action(name).with_icon(icon),
                    move |this, window, cx| this.new_session_as(machine, &id, None, window, cx),
                )
            })
            .collect()
    }

    /// What to do when there is nothing to show: make the first entry in the
    /// project that is open, one row per kind that is switched on.
    fn nothing_open(&self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let theme = Theme::of(cx).clone();
        let workspace = self.workspace.read(cx);
        let Some(ix) = workspace.active else {
            return self.no_project(cx);
        };
        let name = workspace
            .projects
            .get(ix)
            .map(|project| project.path.shown())
            .unwrap_or_default();
        let open = workspace.projects.get(ix);
        let machine = open.map_or(Machine::Local, |project| project.machine);
        let home = open.map(|project| project.path.as_path());
        let offered = new::offered(workspace, machine, home);
        let mut rows: Vec<AnyElement> = Vec::new();
        // One row, and a panel of agents under it once there is a choice to
        // make: a bare "New session" opens on whichever agent is first, and
        // nothing on this screen would say which.
        let session = New::Session(None);
        if offered.sessions && offered.agents.len() > 1 {
            let trigger = self.make_row(
                "session",
                session.label(),
                session.icon(),
                keys::shortcut(&NewSession, window, cx),
                cx,
                move |this, at, window, cx| {
                    let place = at.map_or(Place::Below, Place::At);
                    this.toggle_menu(Menu::Launch, place, Self::launch_rows, window, cx)
                },
            );
            rows.push(
                self.menu_trigger(trigger, Menu::Launch, cx)
                    .relative()
                    .children(self.menu_here(&Menu::Launch, "launch-menu", window, cx))
                    .into_any_element(),
            );
        } else if offered.sessions {
            rows.push(
                self.make_row(
                    "session",
                    session.label(),
                    session.icon(),
                    keys::shortcut(&NewSession, window, cx),
                    cx,
                    move |this, _, window, cx| this.new_session_action(&NewSession, window, cx),
                )
                .into_any_element(),
            );
        }
        for kind in offered.kinds {
            let (id, chord) = match kind {
                New::Board => ("board", keys::shortcut(&NewBoard, window, cx)),
                New::Article => ("article", keys::shortcut(&NewArticle, window, cx)),
                New::Canvas => ("canvas", keys::shortcut(&NewCanvas, window, cx)),
                New::Design => ("design", keys::shortcut(&NewDesign, window, cx)),
                New::Table => ("table", keys::shortcut(&NewTable, window, cx)),
                New::Session(_) => continue,
            };
            rows.push(
                self.make_row(
                    id,
                    kind.label(),
                    kind.icon(),
                    chord,
                    cx,
                    move |this, _, window, cx| match kind {
                        New::Board => this.ask_new_board(ix, window, cx),
                        New::Article => this.new_article(ix, window, cx),
                        New::Canvas => this.new_canvas(ix, window, cx),
                        New::Design => this.new_design(ix, window, cx),
                        New::Table => this.new_table(ix, window, cx),
                        New::Session(_) => {}
                    },
                )
                .into_any_element(),
            );
        }
        theme
            .empty_state(icons::files::Folder, "Nothing open", format!("in {name}"))
            .flex_1()
            .child(make_list(rows))
            .into_any_element()
    }

    /// One line of the invitation: a glyph, a label, the chord that does the
    /// same thing where there is one, and what it makes. A menu row's metrics
    /// and hover rect, because that is what it is — the empty state is the
    /// only place these four live together, and bare text at this size reads
    /// as a sentence rather than a thing to press.
    fn make_row(
        &self,
        id: impl Into<SharedString>,
        label: impl Into<SharedString>,
        glyph: impl Into<Icon>,
        chord: Option<SharedString>,
        cx: &mut Context<Self>,
        make: impl Fn(&mut Self, Option<Point<Pixels>>, &mut Window, &mut Context<Self>) + 'static,
    ) -> Stateful<Div> {
        let theme = Theme::of(cx).clone();
        let (id, label) = (id.into(), label.into());
        let fade = Fade::new(Painter::of(cx), format!("launch-{id}"));
        // An svg paints in its own `text_color` and inherits none, so the glyph
        // cannot ride the row's fade. It takes the row's group instead — the
        // group is named per row so hovering one does not light the rest.
        popover::menu_row(&theme, false, Some(fade))
            .id(id.clone())
            .group(id.clone())
            .child(
                icons::icon(glyph)
                    .size(px(15.))
                    .flex_none()
                    .text_color(theme.text_muted)
                    .group_hover(id, |el| el.text_color(theme.text)),
            )
            .child(div().flex_1().child(label))
            .children(chord.map(|chord| popover::kbd_hint(&theme, chord)))
            // The press carries where it landed, for a row whose menu stands
            // at the pointer. `None` off the keyboard, which has no point to
            // it.
            .on_click(
                cx.listener(move |this, click: &gpui::ClickEvent, window, cx| {
                    make(this, click.mouse_position(), window, cx)
                }),
            )
    }

    /// The session view `on`'s pane draws, where it shows a session.
    fn session_view_of(
        &self,
        on: Option<&Member>,
        cx: &App,
    ) -> Option<gpui::Entity<transcript::SessionView>> {
        self.leaf_of(on, cx)?.read(cx).session_shown(cx)
    }

    /// The view of the session `member` names in the pane showing it.
    pub(crate) fn session_scroll(
        &self,
        member: &Member,
        cx: &App,
    ) -> Option<gpui::Entity<transcript::SessionView>> {
        let id = self.workspace.read(cx).session_id_of(Some(member), cx)?;
        self.leaves
            .iter()
            .map(|pane| pane.read(cx))
            .filter(|pane| pane.entry == *member)
            .flat_map(|pane| pane.sessions.iter())
            .find(|view| view.read(cx).session == id)
            .cloned()
    }

    /// Every pane's view of session `id`.
    pub(crate) fn session_views(
        &self,
        id: SessionId,
        cx: &App,
    ) -> Vec<gpui::Entity<transcript::SessionView>> {
        self.leaves
            .iter()
            .flat_map(|pane| pane.read(cx).sessions.iter())
            .filter(|view| view.read(cx).session == id)
            .cloned()
            .collect()
    }

    /// Scroll the focused pane's view of session `id` to turn `turn`, from 0.
    pub(crate) fn reveal_session_turn(
        &mut self,
        id: SessionId,
        turn: usize,
        cx: &mut Context<Self>,
    ) {
        self.sync_items(cx);
        if let Some(view) = self
            .session_view_of(self.focused_entry(cx).as_ref(), cx)
            .filter(|view| view.read(cx).session == id)
        {
            view.read(cx).state.reveal_turn(turn);
        }
    }

    /// Put what the focused pane's transcript has selected on the clipboard.
    /// Answers whether there was anything.
    pub(crate) fn copy_transcript_selection(&mut self, cx: &mut Context<Self>) -> bool {
        self.leaf()
            .cloned()
            .is_some_and(|pane| pane.update(cx, |pane, cx| pane.copy_transcript_selection(cx)))
    }

    /// The queue under session `id`'s transcript in `on`'s pane — see
    /// [`Tab::queue`].
    pub(crate) fn queue(
        &mut self,
        id: SessionId,
        on: Option<&Member>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        self.leaf_of(on, cx).cloned()?.update(cx, |pane, cx| {
            pane.queue(id, window, cx)
                .map(IntoElement::into_any_element)
        })
    }

    /// A pick from one of the composer's switches — the session's mode, or a
    /// config option like the model.
    fn switch(
        &mut self,
        session: SessionId,
        id: &SwitchId,
        value: &SharedString,
        cx: &mut Context<Self>,
    ) {
        let value = value.to_string();
        self.workspace.update(cx, |workspace, cx| match id {
            SwitchId::Mode => workspace.set_session_mode(session, value, cx),
            SwitchId::Config(config) => workspace.set_session_config(
                session,
                config.to_string(),
                SessionConfigOptionValue::ValueId {
                    value: value.into(),
                },
                cx,
            ),
        });
        cx.notify();
    }
}

#[cfg(test)]
#[path = "../../tests/unit/queued_images.rs"]
mod queued_image_tests;

#[cfg(test)]
#[path = "../../tests/unit/composer_footer.rs"]
mod composer_footer_tests;

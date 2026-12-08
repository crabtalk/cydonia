//! A project opened on another machine, in one modal: the ssh target, typed or
//! picked from the saved servers; ssh's password and 2FA prompts while it
//! connects; then the server's folders, from its home directory down.
//!
//! A prompt that arrives with no `Connect` up, from a reconnection, raises one
//! holding the prompt alone, which closes once it is answered. Dismissed
//! before a folder is opened, a `Connect` disconnects the server it connected
//! to, and a prompt dismissed unanswered cancels its connection.

use crate::{
    model::{
        host::Host,
        machines::{self, Prompted},
        project::Machine,
        workspace::Workspace,
    },
    view::{
        kit::{
            dialog::{self, Dialog},
            form, list,
        },
        window::root::Cydonia,
    },
};
use bezel::{
    gpui::{
        self, App, Context, DismissEvent, Entity, EventEmitter, FocusHandle, Focusable, KeyBinding,
        SharedString, Subscription, Task, Window, actions, div, prelude::*, px,
    },
    motion::Painter,
    theme::Theme,
    ui::{
        icons::{self, Icon},
        input::TextField,
        loaders, popover, scroll,
        widgets::ICON_GLYPH,
    },
};
use cupola::client::{host::HostId, session::Status};
use cydonia_server::delegate::Prompt;
use protocol::{
    file::{self, Directories},
    files,
};
use std::path::PathBuf;

/// Claimed on the modal's fields, so `enter` takes the step shown.
const CONNECT_CONTEXT: &str = "CydoniaConnect";

actions!(cydonia_connect, [Submit]);

pub fn bindings() -> Vec<KeyBinding> {
    vec![KeyBinding::new("enter", Submit, Some(CONNECT_CONTEXT))]
}

/// A connection asked for and a folder not yet opened on it, as a modal.
pub(crate) struct Connect {
    workspace: Entity<Workspace>,
    /// The ssh target: `[user@]host`, or a `Host` from the ssh config.
    target: Entity<TextField>,
    /// The server connected to, from the target. `None` for a modal raised
    /// for a prompt alone.
    machine: Option<HostId>,
    /// Raised for a prompt alone, from a reconnection.
    alone: bool,
    /// Whether this modal started the connection, and so ends it when
    /// dismissed before a folder is opened.
    started: bool,
    /// Whether the server's connection has been seen under way, so its end is
    /// a failure.
    seen: bool,
    /// ssh's prompt waiting for its answer, and the answer's field.
    prompt: Option<(Prompt, Entity<TextField>)>,
    /// The folder shown: the one listed, or one typed.
    path: Entity<TextField>,
    /// The directory listed, as the server last answered.
    listed: Option<Directories>,
    /// What was wrong last time.
    error: Option<SharedString>,
    _watch: Option<Subscription>,
    _reading: Task<()>,
}

impl Cydonia {
    /// Raise the modal at its first step.
    pub(crate) fn ask_connect(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.close_menu(cx);
        let workspace = self.workspace.clone();
        self.toggle_modal(window, cx, move |_, cx| Connect::new(workspace, None, cx));
    }

    /// Hand each ssh prompt the machines hold to the `Connect` up, or raise
    /// one for it. Called once, with the window.
    pub(crate) fn take_prompts(&self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(machines) = machines::of(cx) {
            cx.subscribe_in(&machines, window, |this, _, _: &Prompted, window, cx| {
                this.take_prompt(window, cx)
            })
            .detach();
        }
    }

    /// Take the oldest ssh prompt no window has taken.
    fn take_prompt(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(prompt) = machines::of(cx)
            .and_then(|machines| machines.update(cx, |machines, _| machines.take_prompt()))
        else {
            return;
        };
        if let Some(connect) = self.modals.read(cx).active::<Connect>() {
            connect.update(cx, |connect, cx| connect.ask(prompt, window, cx));
            return;
        }
        let workspace = self.workspace.clone();
        self.toggle_modal(window, cx, move |_, cx| {
            Connect::new(workspace, Some(prompt), cx)
        });
    }
}

impl Connect {
    fn new(workspace: Entity<Workspace>, prompt: Option<Prompt>, cx: &mut Context<Self>) -> Self {
        cx.on_release(|this, cx| {
            if let (Some(id), true) = (this.machine, this.started)
                && let Some(machines) = machines::of(cx)
            {
                machines.update(cx, |machines, cx| machines.disconnect(id, cx));
            }
        })
        .detach();
        Self {
            workspace,
            target: form::field(CONNECT_CONTEXT, SharedString::default(), "user@host", cx),
            machine: None,
            alone: prompt.is_some(),
            started: false,
            seen: false,
            prompt: prompt.map(|prompt| {
                let answer = Self::answer_field(&prompt, cx);
                (prompt, answer)
            }),
            path: form::field(
                CONNECT_CONTEXT,
                SharedString::default(),
                "/path/to/folder",
                cx,
            ),
            listed: None,
            error: None,
            _watch: None,
            _reading: Task::ready(()),
        }
    }

    /// The field `prompt` is answered in: hidden unless ssh asks a yes/no
    /// question.
    fn answer_field(prompt: &Prompt, cx: &mut App) -> Entity<TextField> {
        match prompt.text.contains("yes/no") {
            true => form::field(CONNECT_CONTEXT, SharedString::default(), "", cx),
            false => form::secret(CONNECT_CONTEXT, cx),
        }
    }

    /// Show ssh's `prompt` in place of the step, its field focused.
    fn ask(&mut self, prompt: Prompt, window: &mut Window, cx: &mut Context<Self>) {
        let answer = Self::answer_field(&prompt, cx);
        window.focus(&answer.focus_handle(cx), cx);
        self.prompt = Some((prompt, answer));
        cx.notify();
    }

    /// `enter` and the prominent button: connect, answer the prompt, or go
    /// into the folder typed.
    fn submit(&mut self, _: &Submit, window: &mut Window, cx: &mut Context<Self>) {
        if self.prompt.is_some() {
            self.answer(window, cx);
        } else if self.listed.is_some() {
            let path = self.path.read(cx).content().trim().to_owned();
            if !path.is_empty() {
                self.list(Some(PathBuf::from(path)), window, cx);
            }
        } else if self.machine.is_none() {
            let target = self.target.read(cx).content().trim().to_owned();
            self.connect(target, window, cx);
        }
    }

    /// Connect to the server at `target`, saving it where it is not, and list
    /// its home directory once it answers.
    fn connect(&mut self, target: String, window: &mut Window, cx: &mut Context<Self>) {
        let Some(machines) = machines::of(cx) else {
            return;
        };
        if target.is_empty() {
            self.error = Some("Type a server to connect to: user@host.".into());
            cx.notify();
            return;
        }
        self.target
            .update(cx, |field, cx| field.set_content(target.clone(), cx));
        let connected = machines.update(cx, |machines, cx| {
            let id = machines.add(&target, cx)?;
            let idle = machines
                .listed()
                .iter()
                .find(|machine| machine.id == id)
                .is_none_or(|machine| machine.status == Status::Disconnected);
            machines.connect(id, cx)?;
            anyhow::Ok((id, idle))
        });
        let (id, idle) = match connected {
            Ok(connected) => connected,
            Err(error) => {
                self.error = Some(format!("{error:#}").into());
                cx.notify();
                return;
            }
        };
        self.machine = Some(id);
        self.started = idle;
        self.seen = !idle;
        self.error = None;
        self._watch = Some(cx.observe(&machines, move |this, machines, cx| {
            let Some(machine) = machines
                .read(cx)
                .listed()
                .into_iter()
                .find(|machine| machine.id == id)
            else {
                return;
            };
            if machine.status != Status::Disconnected {
                this.seen = true;
                return;
            }
            if this.seen && this.machine == Some(id) && this.listed.is_none() {
                this.error = Some(
                    machine
                        .failure
                        .unwrap_or_else(|| "The connection ended.".to_owned())
                        .into(),
                );
                this.machine = None;
                this.started = false;
                this._watch = None;
                cx.notify();
            }
        }));
        self.list(None, window, cx);
        cx.notify();
    }

    /// Send the prompt its answer. A modal raised for the prompt alone closes.
    fn answer(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some((prompt, field)) = self.prompt.take() else {
            return;
        };
        let answer = field.read(cx).content().to_string();
        let _ = prompt.answer.send(Some(answer));
        if self.alone {
            cx.emit(DismissEvent);
            return;
        }
        window.focus(&self.focus_handle(cx), cx);
        cx.notify();
    }

    /// Ask the server for the directories in `path`, its home directory
    /// where `None`, and list them once they arrive.
    fn list(&mut self, path: Option<PathBuf>, window: &mut Window, cx: &mut Context<Self>) {
        let Some(id) = self.machine else {
            return;
        };
        let answer = Host::ask(cx, Machine::Saved(id), |ticket| {
            files::Request::directories { path, ticket }
        });
        self._reading = cx.spawn_in(window, async move |this, cx| {
            let Ok(file::Event::Directories { directories, .. }) = answer.await else {
                return;
            };
            let _ = this.update_in(cx, |this, window, cx| {
                match directories {
                    Ok(listed) => {
                        let shown = listed.path.to_string_lossy().into_owned();
                        this.path
                            .update(cx, |field, cx| field.set_content(shown, cx));
                        let first = this.listed.is_none();
                        this.listed = Some(listed);
                        this.error = None;
                        if first && this.prompt.is_none() {
                            window.focus(&this.path.focus_handle(cx), cx);
                        }
                    }
                    Err(why) => this.error = Some(why.into()),
                }
                cx.notify();
            });
        });
    }

    /// Open the folder shown as a project on the server.
    fn open(&mut self, cx: &mut Context<Self>) {
        let Some(id) = self.machine else {
            return;
        };
        let path = self.path.read(cx).content().trim().to_owned();
        if path.is_empty() {
            return;
        }
        self.workspace.update(cx, |workspace, cx| {
            workspace.open_project_on(Machine::Saved(id), PathBuf::from(path), cx)
        });
        self.started = false;
        cx.emit(DismissEvent);
    }

    /// A row of one of the modal's lists: `mark`, then `label`.
    fn row(
        &self,
        key: String,
        first: bool,
        mark: impl Into<Icon>,
        label: String,
        cx: &mut Context<Self>,
    ) -> gpui::Stateful<gpui::Div> {
        let theme = Theme::of(cx).clone();
        list::row(&theme, first)
            .id(SharedString::from(key))
            .child(
                icons::icon(mark)
                    .size(px(ICON_GLYPH))
                    .flex_none()
                    .text_color(theme.text_muted),
            )
            .child(div().flex_1().min_w_0().truncate().child(label))
    }

    /// The saved servers, each connected to when pressed.
    fn servers(&self, cx: &mut Context<Self>) -> Vec<gpui::AnyElement> {
        let Some(machines) = machines::of(cx) else {
            return Vec::new();
        };
        let saved: Vec<String> = machines
            .read(cx)
            .listed()
            .into_iter()
            .filter_map(|machine| machine.place)
            .collect();
        saved
            .into_iter()
            .enumerate()
            .map(|(ix, place)| {
                self.row(
                    format!("connect-server-{ix}"),
                    ix == 0,
                    icons::development::Server,
                    place.clone(),
                    cx,
                )
                .on_click(
                    cx.listener(move |this, _, window, cx| this.connect(place.clone(), window, cx)),
                )
                .into_any_element()
            })
            .collect()
    }

    /// The directories listed, each gone into when pressed.
    fn folders(&self, cx: &mut Context<Self>) -> Vec<gpui::AnyElement> {
        let Some(listed) = self.listed.clone() else {
            return Vec::new();
        };
        let parent = listed
            .parent
            .map(|parent| ("connect-folder-parent".to_owned(), "..".to_owned(), parent));
        let names = listed.names.iter().enumerate().map(|(ix, name)| {
            (
                format!("connect-folder-{ix}"),
                name.clone(),
                listed.path.join(name),
            )
        });
        parent
            .into_iter()
            .chain(names)
            .enumerate()
            .map(|(ix, (key, label, path))| {
                self.row(key, ix == 0, icons::files::Folder, label, cx)
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.list(Some(path.clone()), window, cx)
                    }))
                    .into_any_element()
            })
            .collect()
    }
}

impl EventEmitter<DismissEvent> for Connect {}

impl Focusable for Connect {
    fn focus_handle(&self, cx: &App) -> FocusHandle {
        match (&self.prompt, &self.listed) {
            (Some((_, answer)), _) => answer.focus_handle(cx),
            (None, Some(_)) => self.path.focus_handle(cx),
            (None, None) => self.target.focus_handle(cx),
        }
    }
}

impl Render for Connect {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = Theme::of(cx).clone();
        let target = self.target.read(cx).content().trim().to_owned();
        let server = match target.is_empty() {
            true => "Connect to a Server".to_owned(),
            false => format!("Connect to {target}"),
        };
        // The folders' list holds its height as it changes; the servers' is
        // as tall as they are.
        let choices = |rows: Vec<gpui::AnyElement>, held: bool| {
            list::inset(&theme)
                .child(
                    div()
                        .id("connect-list")
                        .max_h(px(240.))
                        .when(held, |el| el.h(px(240.)))
                        .map(|el| scroll::scrolls(el, scroll::Axes::Vertical))
                        .flex()
                        .flex_col()
                        .children(rows),
                )
                .into_any_element()
        };
        let (title, body, answer): (String, Vec<gpui::AnyElement>, &'static str) =
            match (&self.prompt, self.machine, &self.listed) {
                (Some((prompt, field)), _, _) => (
                    server,
                    vec![form::stacked(
                        &theme,
                        prompt.text.trim().to_owned(),
                        field.clone(),
                    )],
                    "Continue",
                ),
                (None, Some(_), Some(_)) => (
                    format!("Open a Folder on {target}"),
                    vec![
                        form::stacked(&theme, "Folder:", self.path.clone()),
                        choices(self.folders(cx), true),
                    ],
                    "Open",
                ),
                (None, Some(_), None) => (
                    server,
                    vec![form::stacked(
                        &theme,
                        "Server address:",
                        self.target.clone(),
                    )],
                    "Connect",
                ),
                (None, None, _) => {
                    let servers = self.servers(cx);
                    (
                        "Connect to a Server".to_owned(),
                        [form::stacked(
                            &theme,
                            "Server address:",
                            self.target.clone(),
                        )]
                        .into_iter()
                        .chain((!servers.is_empty()).then(|| choices(servers, false)))
                        .collect(),
                        "Connect",
                    )
                }
            };
        let connecting = (self.prompt.is_some() || self.machine.is_some()) && self.listed.is_none();
        let lead = connecting.then(|| {
            div()
                .flex()
                .flex_row()
                .items_center()
                .gap(px(6.))
                .child(loaders::mini_gradient_spinner(
                    "connect-connecting",
                    2.5,
                    Painter::of(cx),
                    cx,
                ))
                .child(dialog::note(&theme, "Connecting\u{2026}"))
                .into_any_element()
        });
        let opens = self.prompt.is_none() && self.listed.is_some();
        let dialog = Dialog {
            id: "connect-dialog",
            wide: true,
            title: popover::dialog_title(&theme, title).into_any_element(),
            body: body
                .into_iter()
                .chain(
                    self.error
                        .clone()
                        .map(|why| form::error(&theme, why).into_any_element()),
                )
                .collect(),
            answers: dialog::answers(
                &theme,
                "connect",
                lead,
                Some(Box::new(cx.listener(|_, _, _, cx| cx.emit(DismissEvent)))),
                answer,
                Box::new(cx.listener(move |this, _, window, cx| match opens {
                    true => this.open(cx),
                    false => this.submit(&Submit, window, cx),
                })),
            )
            .into_any_element(),
        }
        .show(
            &theme,
            window,
            cx.listener(|_, _, _, cx| cx.emit(DismissEvent)),
        );
        div().on_action(cx.listener(Self::submit)).child(dialog)
    }
}

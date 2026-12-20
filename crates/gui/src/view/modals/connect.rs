//! A project opened on another machine, in one modal: the ssh target, typed or
//! picked from the saved servers; ssh's password and 2FA prompts while it
//! connects; then the server's folders, from its home directory down, in a
//! picker whose query is a path: the folder it names up to its last `/` is
//! listed, filtered by what follows.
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
            form, list, picker,
        },
        window::root::Cydonia,
    },
};
use bezel::{
    gpui::{
        self, App, Context, DismissEvent, Entity, EventEmitter, FocusHandle, Focusable, KeyBinding,
        ScrollHandle, SharedString, Subscription, Task, Window, actions, div, prelude::*, px,
    },
    motion::Painter,
    theme::{TextStyle, Theme, Typeset as _},
    ui::{
        icons::{self, Icon},
        input::{FieldEvent, TextField},
        loaders, popover, scroll,
        widgets::ICON_GLYPH,
    },
};
use cupola::client::{host::HostId, session::Status};
use cydonia_server::delegate::Prompt;
use protocol::{file, files};
use std::{
    collections::HashMap,
    path::{Path, PathBuf},
};

/// Claimed on the modal's fields, so `enter` takes the step shown.
const CONNECT_CONTEXT: &str = "CydoniaConnect";
/// Claimed on the folders' query.
const FOLDERS_CONTEXT: &str = "CydoniaFolders";

actions!(
    cydonia_connect,
    [Submit, SelectNext, SelectPrev, Pick, Complete]
);

pub fn bindings() -> Vec<KeyBinding> {
    let folders = Some(FOLDERS_CONTEXT);
    vec![
        KeyBinding::new("enter", Submit, Some(CONNECT_CONTEXT)),
        KeyBinding::new("down", SelectNext, folders),
        KeyBinding::new("ctrl-n", SelectNext, folders),
        KeyBinding::new("up", SelectPrev, folders),
        KeyBinding::new("ctrl-p", SelectPrev, folders),
        KeyBinding::new("enter", Pick, folders),
        KeyBinding::new("tab", Complete, folders),
    ]
}

/// A row of the folders' picker.
#[derive(Clone)]
enum Choice {
    /// Open the folder the query names.
    Open,
    /// Go into this folder of it.
    Folder(String),
}

/// A connection asked for and a folder not yet opened on it, as a modal.
pub(crate) struct Connect {
    workspace: Entity<Workspace>,
    /// The ssh target: `[user@]host`, or a `Host` from the ssh config.
    /// Disabled while it is being connected to.
    target: Entity<TextField>,
    /// Held while the server is being connected to and no field takes it.
    focus: FocusHandle,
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
    /// The folders' query: a path.
    path: Entity<TextField>,
    /// The home directory, once the server has listed it: the folders'
    /// picker is up.
    home: Option<PathBuf>,
    /// Each folder's directories as the server answered, or why it could
    /// not list them, while the modal is up.
    listings: HashMap<PathBuf, Result<Vec<String>, String>>,
    /// The folder being listed.
    reading: Option<PathBuf>,
    /// The row selected in the folders' picker.
    selected: usize,
    scroll: ScrollHandle,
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
        self.toggle_modal(window, cx, move |window, cx| {
            Connect::new(workspace, None, window, cx)
        });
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
        self.toggle_modal(window, cx, move |window, cx| {
            Connect::new(workspace, Some(prompt), window, cx)
        });
    }
}

impl Connect {
    fn new(
        workspace: Entity<Workspace>,
        prompt: Option<Prompt>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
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
            focus: cx.focus_handle(),
            machine: None,
            alone: prompt.is_some(),
            started: false,
            seen: false,
            prompt: prompt.map(|prompt| {
                let answer = Self::answer_field(&prompt, cx);
                (prompt, answer)
            }),
            path: Self::query(window, cx),
            home: None,
            listings: HashMap::new(),
            reading: None,
            selected: 0,
            scroll: ScrollHandle::new(),
            error: None,
            _watch: None,
            _reading: Task::ready(()),
        }
    }

    /// The folders' query, listing the folder it names as it changes.
    fn query(window: &mut Window, cx: &mut Context<Self>) -> Entity<TextField> {
        let field = cx.new(|cx| {
            TextField::new(cx)
                .with_frame(false)
                .with_key_context(FOLDERS_CONTEXT)
                .with_placeholder("/path/to/folder")
        });
        cx.subscribe_in(&field, window, |this, _, event: &FieldEvent, window, cx| {
            if matches!(event, FieldEvent::Changed(_)) {
                this.queried(window, cx);
            }
        })
        .detach();
        field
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

    /// `enter` and the prominent button: connect, or answer the prompt.
    fn submit(&mut self, _: &Submit, window: &mut Window, cx: &mut Context<Self>) {
        if self.prompt.is_some() {
            self.answer(window, cx);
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
        self.target
            .update(cx, |field, cx| field.set_disabled(true, window, cx));
        window.focus(&self.focus, cx);
        self.started = idle;
        self.seen = !idle;
        self.error = None;
        self._watch = Some(
            cx.observe_in(&machines, window, move |this, machines, window, cx| {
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
                    cx.notify();
                    return;
                }
                if this.seen && this.machine == Some(id) && this.home.is_none() {
                    this.error = Some(
                        machine
                            .failure
                            .unwrap_or_else(|| "The connection ended.".to_owned())
                            .into(),
                    );
                    this.machine = None;
                    this.target
                        .update(cx, |field, cx| field.set_disabled(false, window, cx));
                    window.focus(&this.target.focus_handle(cx), cx);
                    this.started = false;
                    this._watch = None;
                    cx.notify();
                }
            }),
        );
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
    /// where `None`, and keep them once they arrive. The home directory's
    /// listing puts up the folders' picker, its query that directory.
    fn list(&mut self, path: Option<PathBuf>, window: &mut Window, cx: &mut Context<Self>) {
        let Some(id) = self.machine else {
            return;
        };
        self.reading = path.clone();
        let asked = path.clone();
        let answer = Host::ask(cx, Machine::Saved(id), |ticket| {
            files::Request::directories { path, ticket }
        });
        self._reading = cx.spawn_in(window, async move |this, cx| {
            let Ok(file::Event::Directories { directories, .. }) = answer.await else {
                return;
            };
            let _ = this.update_in(cx, |this, window, cx| {
                this.reading = None;
                match (directories, asked) {
                    (Ok(listed), asked) => {
                        let first = asked.is_none();
                        let path = Self::folder(&listed.path);
                        this.listings.insert(path.clone(), Ok(listed.names));
                        if first {
                            this.home = Some(path.clone());
                            this.error = None;
                            this.path
                                .update(cx, |field, cx| field.set_content(Self::shown(&path), cx));
                            if this.prompt.is_none() {
                                window.focus(&this.path.focus_handle(cx), cx);
                            }
                        }
                    }
                    (Err(why), Some(asked)) => {
                        this.listings.insert(asked, Err(why));
                    }
                    (Err(why), None) => this.error = Some(why.into()),
                }
                cx.notify();
            });
        });
    }

    /// `path` with no trailing `/` or `.`, as listings are kept.
    fn folder(path: &Path) -> PathBuf {
        path.components().collect()
    }

    /// `path` as the query shows a folder: ending in `/`.
    fn shown(path: &Path) -> String {
        let shown = path.to_string_lossy();
        match shown.ends_with('/') {
            true => shown.into_owned(),
            false => format!("{shown}/"),
        }
    }

    /// The folder the query names up to its last `/`, and what follows it.
    /// A query not starting at `/` is under the home directory, `~` being
    /// the home directory itself.
    fn place(&self, cx: &App) -> Option<(PathBuf, String)> {
        let home = self.home.as_ref()?;
        let query = self.path.read(cx).content().trim_start().to_owned();
        let (folder, partial) = match query.rfind('/') {
            Some(at) => (query[..=at].to_owned(), query[at + 1..].to_owned()),
            None => (String::new(), query),
        };
        let folder = match folder.strip_prefix('~') {
            Some(rest) => home.join(rest.trim_start_matches('/')),
            None => home.join(folder),
        };
        Some((Self::folder(&folder), partial))
    }

    /// The query changed: list the folder it names where it is not, and
    /// select the first row.
    fn queried(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.selected = 0;
        self.scroll.scroll_to_item(0);
        if let Some((folder, _)) = self.place(cx)
            && !self.listings.contains_key(&folder)
            && self.reading.as_ref() != Some(&folder)
        {
            self.list(Some(folder), window, cx);
        }
        cx.notify();
    }

    /// The folder the query names, and its rows: opening it, then its
    /// directories, or those whose names hold what follows its last `/`,
    /// starting with it first. `Err` says why there are none.
    fn choices(&self, cx: &App) -> (PathBuf, Result<Vec<Choice>, String>) {
        let Some((folder, partial)) = self.place(cx) else {
            return (PathBuf::new(), Ok(Vec::new()));
        };
        let names = match self.listings.get(&folder) {
            Some(Ok(names)) => names,
            Some(Err(why)) => return (folder, Err(why.clone())),
            None => return (folder, Err("Reading\u{2026}".to_owned())),
        };
        if partial.is_empty() {
            let choices = std::iter::once(Choice::Open)
                .chain(names.iter().cloned().map(Choice::Folder))
                .collect();
            return (folder, Ok(choices));
        }
        let partial = partial.to_lowercase();
        let (mut starting, mut holding) = (Vec::new(), Vec::new());
        for name in names {
            let lower = name.to_lowercase();
            if lower.starts_with(&partial) {
                starting.push(Choice::Folder(name.clone()));
            } else if lower.contains(&partial) {
                holding.push(Choice::Folder(name.clone()));
            }
        }
        starting.append(&mut holding);
        match starting.is_empty() {
            true => (folder, Err("No matching folder".to_owned())),
            false => (folder, Ok(starting)),
        }
    }

    fn select_next(&mut self, _: &SelectNext, _: &mut Window, cx: &mut Context<Self>) {
        self.step(1, cx);
    }

    fn select_prev(&mut self, _: &SelectPrev, _: &mut Window, cx: &mut Context<Self>) {
        self.step(-1, cx);
    }

    fn step(&mut self, by: isize, cx: &mut Context<Self>) {
        let len = self.choices(cx).1.map_or(0, |choices| choices.len());
        if len == 0 {
            return;
        }
        self.selected = (self.selected as isize + by).rem_euclid(len as isize) as usize;
        self.scroll.scroll_to_item(self.selected);
        cx.notify();
    }

    /// `enter`: open the folder, or go into the directory selected.
    fn pick(&mut self, _: &Pick, _: &mut Window, cx: &mut Context<Self>) {
        self.choose(self.selected, cx);
    }

    /// `tab`: go into the directory selected.
    fn complete(&mut self, _: &Complete, _: &mut Window, cx: &mut Context<Self>) {
        if let (_, Ok(choices)) = self.choices(cx)
            && let Some(Choice::Folder(_)) = choices.get(self.selected)
        {
            self.choose(self.selected, cx);
        }
    }

    /// Take row `ix`: open the folder, or put the directory in the query.
    fn choose(&mut self, ix: usize, cx: &mut Context<Self>) {
        let (folder, Ok(choices)) = self.choices(cx) else {
            return;
        };
        match choices.get(ix) {
            Some(Choice::Open) => self.open(folder, cx),
            Some(Choice::Folder(name)) => {
                let shown = Self::shown(&folder.join(name));
                self.path
                    .update(cx, |field, cx| field.set_content(shown, cx));
            }
            None => {}
        }
    }

    /// Open `folder` as a project on the server.
    fn open(&mut self, folder: PathBuf, cx: &mut Context<Self>) {
        let Some(id) = self.machine else {
            return;
        };
        self.workspace.update(cx, |workspace, cx| {
            workspace.open_project_on(Machine::Saved(id), folder, cx)
        });
        self.started = false;
        cx.emit(DismissEvent);
    }

    /// The folders' picker.
    fn folders(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let theme = Theme::of(cx).clone();
        let target = self.target.read(cx).content().trim().to_owned();
        let (_, choices) = self.choices(cx);
        let rows: Vec<gpui::AnyElement> = match choices {
            Ok(choices) => choices
                .into_iter()
                .enumerate()
                .map(|(ix, choice)| {
                    let (mark, label): (Icon, String) = match choice {
                        Choice::Open => (
                            icons::arrows::CornerUpRight.into(),
                            "Open this folder".to_owned(),
                        ),
                        Choice::Folder(name) => (icons::files::Folder.into(), name),
                    };
                    picker::row(&theme, ("connect-folder", ix), ix == self.selected)
                        .child(
                            icons::icon(mark)
                                .size(px(14.))
                                .flex_none()
                                .text_color(theme.text_muted),
                        )
                        .child(div().flex_1().min_w_0().truncate().child(label))
                        .on_click(cx.listener(move |this, _, _, cx| this.choose(ix, cx)))
                        .into_any_element()
                })
                .collect(),
            Err(why) => vec![picker::note(&theme, why).into_any_element()],
        };
        picker::scrim(&theme, "connect-scrim")
            .on_click(cx.listener(|_, _, _, cx| cx.emit(DismissEvent)))
            .child(
                picker::frame(&theme, "connect-folders")
                    .h(px(picker::HEIGHT))
                    .on_action(cx.listener(Self::select_next))
                    .on_action(cx.listener(Self::select_prev))
                    .on_action(cx.listener(Self::pick))
                    .on_action(cx.listener(Self::complete))
                    .child(picker::bar(
                        &theme,
                        Some(icons::development::Server.into()),
                        target,
                    ))
                    .child(picker::bar(&theme, None, self.path.clone()))
                    .child(
                        picker::rows("connect-folder-rows")
                            .track_scroll(&self.scroll)
                            .text_style(TextStyle::Body)
                            .text_color(theme.text)
                            .children(rows),
                    ),
            )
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
}

impl EventEmitter<DismissEvent> for Connect {}

impl Focusable for Connect {
    fn focus_handle(&self, cx: &App) -> FocusHandle {
        match (&self.prompt, &self.home, self.machine) {
            (Some((_, answer)), _, _) => answer.focus_handle(cx),
            (None, Some(_), _) => self.path.focus_handle(cx),
            (None, None, Some(_)) => self.focus.clone(),
            (None, None, None) => self.target.focus_handle(cx),
        }
    }
}

impl Render for Connect {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if self.prompt.is_none() && self.home.is_some() {
            return self.folders(cx).into_any_element();
        }
        let theme = Theme::of(cx).clone();
        let target = self.target.read(cx).content().trim().to_owned();
        let server = match target.is_empty() {
            true => "Connect to a Server".to_owned(),
            false => format!("Connect to {target}"),
        };
        let choices = |rows: Vec<gpui::AnyElement>| {
            list::inset(&theme)
                .child(
                    div()
                        .id("connect-list")
                        .max_h(px(240.))
                        .map(|el| scroll::scrolls(el, scroll::Axes::Vertical))
                        .flex()
                        .flex_col()
                        .children(rows),
                )
                .into_any_element()
        };
        let (title, body, answer): (String, Vec<gpui::AnyElement>, &'static str) =
            match (&self.prompt, self.machine) {
                (Some((prompt, field)), _) => (
                    server,
                    vec![form::stacked(
                        &theme,
                        prompt.text.trim().to_owned(),
                        field.clone(),
                    )],
                    "Continue",
                ),
                (None, Some(_)) => (
                    server,
                    vec![form::stacked(
                        &theme,
                        "Server address:",
                        self.target.clone(),
                    )],
                    "Connect",
                ),
                (None, None) => {
                    let servers = self.servers(cx);
                    (
                        "Connect to a Server".to_owned(),
                        [form::stacked(
                            &theme,
                            "Server address:",
                            self.target.clone(),
                        )]
                        .into_iter()
                        .chain((!servers.is_empty()).then(|| choices(servers)))
                        .collect(),
                        "Connect",
                    )
                }
            };
        let connecting = (self.prompt.is_some() || self.machine.is_some()) && self.home.is_none();
        let doing = self
            .machine
            .and_then(|id| {
                machines::of(cx)?
                    .read(cx)
                    .listed()
                    .into_iter()
                    .find(|machine| machine.id == id)?
                    .doing()
            })
            .unwrap_or_else(|| "Connecting\u{2026}".to_owned());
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
                .child(dialog::note(&theme, doing))
                .into_any_element()
        });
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
                (self.prompt.is_some() || !connecting).then(|| -> dialog::Answer {
                    Box::new(cx.listener(|this, _, window, cx| this.submit(&Submit, window, cx)))
                }),
            )
            .into_any_element(),
        }
        .show(
            &theme,
            window,
            cx.listener(|_, _, _, cx| cx.emit(DismissEvent)),
        );
        div()
            .track_focus(&self.focus)
            .on_action(cx.listener(Self::submit))
            .child(dialog)
            .into_any_element()
    }
}

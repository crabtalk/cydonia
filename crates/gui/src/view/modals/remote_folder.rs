//! The folder a project is opened in on a connected machine: its directories
//! listed by the machine, from its home directory down.

use crate::{
    model::{host::Host, machines, project::Machine, workspace::Workspace},
    view::{
        kit::{
            dialog::{Dialog, answers},
            form,
        },
        window::root::Cydonia,
    },
};
use bezel::{
    gpui::{
        self, App, Context, DismissEvent, Entity, EventEmitter, FocusHandle, Focusable, KeyBinding,
        SharedString, Task, Window, actions, div, prelude::*, px,
    },
    motion::{Fade, Painter},
    theme::Theme,
    ui::{icons, input::TextField, popover, scroll},
};
use cupola::client::host::HostId;
use protocol::{
    file::{self, Directories},
    files,
};
use std::path::PathBuf;

/// Claimed on the dialog's field, so `enter` opens the folder typed.
const FOLDER_CONTEXT: &str = "CydoniaRemoteFolder";

actions!(cydonia_remote_folder, [OpenFolder]);

pub fn bindings() -> Vec<KeyBinding> {
    vec![KeyBinding::new("enter", OpenFolder, Some(FOLDER_CONTEXT))]
}

/// A folder being picked on a connected machine, as a modal.
pub(crate) struct RemoteFolder {
    workspace: Entity<Workspace>,
    machine: HostId,
    /// What the machine is listed under.
    name: String,
    /// The folder to open, typed or picked.
    path: Entity<TextField>,
    /// The directory listed, as the machine last answered.
    listed: Option<Directories>,
    /// Why the last listing failed.
    error: Option<SharedString>,
    _reading: Task<()>,
}

impl Cydonia {
    /// Raise the folder picker on machine `machine`.
    pub(crate) fn ask_remote_folder(
        &mut self,
        machine: HostId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.close_menu(cx);
        let workspace = self.workspace.clone();
        let name = machines::of(cx)
            .and_then(|machines| machines.read(cx).name(machine))
            .unwrap_or_default();
        self.toggle_modal(window, cx, move |_, cx| {
            let mut picker = RemoteFolder {
                workspace,
                machine,
                name,
                path: form::field(
                    FOLDER_CONTEXT,
                    SharedString::default(),
                    "/path/to/folder",
                    cx,
                ),
                listed: None,
                error: None,
                _reading: Task::ready(()),
            };
            picker.list(None, cx);
            picker
        });
    }
}

impl RemoteFolder {
    /// Ask the machine for the directories in `path`, its home directory
    /// where `None`, and list them once they arrive.
    fn list(&mut self, path: Option<PathBuf>, cx: &mut Context<Self>) {
        let answer = Host::ask(cx, Machine::Saved(self.machine), |ticket| {
            files::Request::directories { path, ticket }
        });
        self._reading = cx.spawn(async move |this, cx| {
            let Ok(file::Event::Directories { directories, .. }) = answer.await else {
                return;
            };
            let _ = this.update(cx, |this, cx| {
                match directories {
                    Ok(listed) => {
                        let shown = listed.path.to_string_lossy().into_owned();
                        this.path
                            .update(cx, |field, cx| field.set_content(shown, cx));
                        this.listed = Some(listed);
                        this.error = None;
                    }
                    Err(why) => this.error = Some(why.into()),
                }
                cx.notify();
            });
        });
    }

    fn open(&mut self, _: &OpenFolder, _: &mut Window, cx: &mut Context<Self>) {
        let path = self.path.read(cx).content().trim().to_owned();
        if path.is_empty() {
            return;
        }
        let machine = Machine::Saved(self.machine);
        self.workspace.update(cx, |workspace, cx| {
            workspace.open_project_on(machine, PathBuf::from(path), cx)
        });
        cx.emit(DismissEvent);
    }

    /// A row for the directory at `path`, `label` its name, listing it when
    /// pressed.
    fn row(
        &self,
        key: String,
        label: String,
        path: PathBuf,
        cx: &mut Context<Self>,
    ) -> gpui::Stateful<gpui::Div> {
        let theme = Theme::of(cx).clone();
        let fade = Fade::new(Painter::of(cx), key.clone());
        popover::menu_row(&theme, false, Some(fade))
            .id(SharedString::from(key))
            .child(
                icons::icon(icons::files::Folder)
                    .size(px(15.))
                    .flex_none()
                    .text_color(theme.text_muted),
            )
            .child(div().flex_1().min_w_0().truncate().child(label))
            .on_click(cx.listener(move |this, _, _, cx| this.list(Some(path.clone()), cx)))
    }
}

impl EventEmitter<DismissEvent> for RemoteFolder {}

impl Focusable for RemoteFolder {
    fn focus_handle(&self, cx: &App) -> FocusHandle {
        self.path.focus_handle(cx)
    }
}

impl Render for RemoteFolder {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = Theme::of(cx).clone();
        let mut rows = Vec::new();
        if let Some(listed) = self.listed.clone() {
            if let Some(parent) = listed.parent {
                rows.push(self.row("remote-folder-parent".into(), "..".into(), parent, cx));
            }
            for (ix, name) in listed.names.iter().enumerate() {
                let path = listed.path.join(name);
                rows.push(self.row(format!("remote-folder-{ix}"), name.clone(), path, cx));
            }
        }
        let list = div()
            .id("remote-folder-list")
            .h(px(240.))
            .map(|el| scroll::scrolls(el, scroll::Axes::Vertical))
            .flex()
            .flex_col()
            .children(rows);
        let title = format!("Open a folder on {}", self.name);
        let dialog = Dialog {
            id: "remote-folder-dialog",
            wide: false,
            title: popover::dialog_title(&theme, title).into_any_element(),
            body: [
                form::row(&theme, "Folder", self.path.clone()),
                list.into_any_element(),
            ]
            .into_iter()
            .chain(
                self.error
                    .clone()
                    .map(|why| form::error(&theme, why).into_any_element()),
            )
            .collect(),
            answers: answers(
                &theme,
                "remote-folder",
                Some(Box::new(cx.listener(|_, _, _, cx| cx.emit(DismissEvent)))),
                "Open",
                Box::new(cx.listener(|this, _, window, cx| this.open(&OpenFolder, window, cx))),
            )
            .into_any_element(),
        }
        .show(
            &theme,
            window,
            cx.listener(|_, _, _, cx| cx.emit(DismissEvent)),
        );
        div().on_action(cx.listener(Self::open)).child(dialog)
    }
}

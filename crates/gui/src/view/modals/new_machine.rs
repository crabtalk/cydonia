//! The question asked before a machine is saved: what to call it, and how it
//! is reached, over ssh or as a process on this machine.

use crate::{
    model::machines,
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
        App, Context, DismissEvent, Entity, EventEmitter, FocusHandle, Focusable, KeyBinding,
        SharedString, Window, actions, div, prelude::*,
    },
    theme::Theme,
    ui::{input::TextField, popover, widgets::Controls},
};

/// Claimed on the dialog's fields, so `enter` saves the machine.
const ADD_CONTEXT: &str = "CydoniaNewMachine";
/// The name a machine on this one gets where none is typed.
const LOCAL_NAME: &str = "This machine";

actions!(cydonia_machine, [CommitMachine]);

pub fn bindings() -> Vec<KeyBinding> {
    vec![KeyBinding::new("enter", CommitMachine, Some(ADD_CONTEXT))]
}

/// A machine asked for and not yet saved, as a modal.
pub(crate) struct NewMachine {
    name: Entity<TextField>,
    /// The ssh destination: `[user@]host`, or a `Host` from the ssh config.
    destination: Entity<TextField>,
    /// Reached as a process on this machine rather than over ssh.
    local: bool,
    /// What was wrong last time. The dialog stays open while there is one.
    error: Option<SharedString>,
}

impl Cydonia {
    /// Raise the question.
    pub(crate) fn ask_new_machine(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.close_menu(cx);
        self.toggle_modal(window, cx, |_, cx| NewMachine {
            name: form::field(ADD_CONTEXT, SharedString::default(), "name it…", cx),
            destination: form::field(ADD_CONTEXT, SharedString::default(), "user@host", cx),
            local: false,
            error: None,
        });
    }
}

impl NewMachine {
    fn save(&mut self, _: &CommitMachine, _: &mut Window, cx: &mut Context<Self>) {
        let Some(machines) = machines::of(cx) else {
            return;
        };
        let destination = self.destination.read(cx).content().trim().to_owned();
        if !self.local && destination.is_empty() {
            self.error = Some("An ssh host needs a destination.".into());
            cx.notify();
            return;
        }
        let name = match self.name.read(cx).content().trim() {
            "" if self.local => LOCAL_NAME.to_owned(),
            "" => destination.clone(),
            typed => typed.to_owned(),
        };
        let reach = (!self.local).then_some(destination.as_str());
        let saved = machines.update(cx, |machines, cx| {
            let id = machines.add(&name, reach, cx)?;
            machines.connect(id, cx)
        });
        match saved {
            Ok(()) => cx.emit(DismissEvent),
            Err(error) => {
                self.error = Some(format!("{error:#}").into());
                cx.notify();
            }
        }
    }
}

impl EventEmitter<DismissEvent> for NewMachine {}

impl Focusable for NewMachine {
    fn focus_handle(&self, cx: &App) -> FocusHandle {
        self.name.focus_handle(cx)
    }
}

impl Render for NewMachine {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = Theme::of(cx).clone();
        let reach = theme.segmented(
            "new-machine-reach",
            ["Over ssh", "This machine"],
            usize::from(self.local),
            cx.listener(|this, ix: &usize, _, cx| {
                this.local = *ix == 1;
                this.error = None;
                cx.notify();
            }),
        );
        let dialog = Dialog {
            id: "new-machine-dialog",
            wide: false,
            title: popover::dialog_title(&theme, "Add machine").into_any_element(),
            body: [
                reach.into_any_element(),
                form::row(&theme, "Name", self.name.clone()),
            ]
            .into_iter()
            .chain((!self.local).then(|| form::row(&theme, "Host", self.destination.clone())))
            .chain(
                self.error
                    .clone()
                    .map(|why| form::error(&theme, why).into_any_element()),
            )
            .collect(),
            answers: answers(
                &theme,
                "new-machine",
                Some(Box::new(cx.listener(|_, _, _, cx| cx.emit(DismissEvent)))),
                "Connect",
                Box::new(cx.listener(|this, _, window, cx| this.save(&CommitMachine, window, cx))),
            )
            .into_any_element(),
        }
        .show(
            &theme,
            window,
            cx.listener(|_, _, _, cx| cx.emit(DismissEvent)),
        );
        div().on_action(cx.listener(Self::save)).child(dialog)
    }
}

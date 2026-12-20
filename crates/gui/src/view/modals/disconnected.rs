//! A connected server the window lost, and its Reconnect.

use crate::{
    model::machines::{self, Lost},
    view::{kit::dialog, window::root::Cydonia},
};
use bezel::{
    gpui::{
        App, Context, DismissEvent, EventEmitter, FocusHandle, Focusable, Window, div, prelude::*,
    },
    theme::Theme,
    ui::popover,
};
use cupola::client::host::HostId;

/// The server lost, as a modal.
pub(crate) struct Disconnected {
    id: HostId,
    name: String,
    /// Why the connection ended.
    failure: Option<String>,
    focus: FocusHandle,
}

impl Cydonia {
    /// Raise [`Disconnected`] for each machine the machines lose. Called once,
    /// with the window.
    pub(crate) fn take_losses(&self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(machines) = machines::of(cx) {
            cx.subscribe_in(&machines, window, |this, machines, Lost(id), window, cx| {
                let Some(machine) = machines
                    .read(cx)
                    .listed()
                    .into_iter()
                    .find(|machine| machine.id == *id)
                else {
                    return;
                };
                let name = machine.place.unwrap_or(machine.name);
                let (id, failure) = (*id, machine.failure);
                this.toggle_modal(window, cx, move |_, cx| Disconnected {
                    id,
                    name,
                    failure,
                    focus: cx.focus_handle(),
                });
            })
            .detach();
        }
    }
}

impl Disconnected {
    /// Connect to the server again, and close.
    fn reconnect(&mut self, cx: &mut Context<Self>) {
        let Some(machines) = machines::of(cx) else {
            return;
        };
        let id = self.id;
        if let Err(error) = machines.update(cx, |machines, cx| machines.connect(id, cx)) {
            self.failure = Some(format!("{error:#}"));
            cx.notify();
            return;
        }
        cx.emit(DismissEvent);
    }
}

impl EventEmitter<DismissEvent> for Disconnected {}

impl Focusable for Disconnected {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl Render for Disconnected {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = Theme::of(cx).clone();
        let message = match &self.failure {
            Some(why) => format!("Your connection to {} has been lost: {why}", self.name),
            None => format!("Your connection to {} has been lost.", self.name),
        };
        div().track_focus(&self.focus).child(
            dialog::Dialog {
                id: "disconnected-dialog",
                wide: false,
                title: popover::dialog_title(&theme, "Disconnected").into_any_element(),
                body: vec![popover::dialog_body(&theme, message).into_any_element()],
                answers: dialog::answers(
                    &theme,
                    "disconnected",
                    None,
                    Some(Box::new(cx.listener(|_, _, _, cx| cx.emit(DismissEvent)))),
                    "Reconnect",
                    Some(Box::new(cx.listener(|this, _, _, cx| this.reconnect(cx)))),
                )
                .into_any_element(),
            }
            .show(
                &theme,
                window,
                cx.listener(|_, _, _, cx| cx.emit(DismissEvent)),
            ),
        )
    }
}

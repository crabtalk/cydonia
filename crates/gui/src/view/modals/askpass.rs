//! One of ssh's password or 2FA prompts, while connecting to a machine: what
//! ssh asks, and the answer typed for it. Dismissed unanswered, it cancels the
//! connection.

use crate::{
    model::machines::{self, Prompted},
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
        Window, actions, div, prelude::*,
    },
    theme::{TextStyle, Theme, Typeset},
    ui::{input::TextField, popover},
};
use cydonia_server::delegate::Prompt;

/// Claimed on the answer's field, so `enter` answers.
const ASK_CONTEXT: &str = "CydoniaAskpass";

actions!(cydonia_askpass, [AnswerPrompt]);

pub fn bindings() -> Vec<KeyBinding> {
    vec![KeyBinding::new("enter", AnswerPrompt, Some(ASK_CONTEXT))]
}

/// A prompt waiting for its answer, as a modal.
pub(crate) struct Askpass {
    /// Taken when it is answered.
    prompt: Option<Prompt>,
    answer: Entity<TextField>,
}

impl Cydonia {
    /// Raise each ssh prompt the machines hold as it arrives, in place of
    /// whatever modal is up. Called once, with the window.
    pub(crate) fn take_prompts(&self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(machines) = machines::of(cx) {
            cx.subscribe_in(&machines, window, |this, _, _: &Prompted, window, cx| {
                this.ask_prompt(window, cx)
            })
            .detach();
        }
    }

    /// Raise the oldest ssh prompt no window has taken.
    fn ask_prompt(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(prompt) = machines::of(cx)
            .and_then(|machines| machines.update(cx, |machines, _| machines.take_prompt()))
        else {
            return;
        };
        self.toggle_modal(window, cx, |_, cx| Askpass {
            prompt: Some(prompt),
            answer: form::secret(ASK_CONTEXT, cx),
        });
    }
}

impl Askpass {
    fn answer(&mut self, _: &AnswerPrompt, _: &mut Window, cx: &mut Context<Self>) {
        if let Some(prompt) = self.prompt.take() {
            let answer = self.answer.read(cx).content().to_string();
            let _ = prompt.answer.send(Some(answer));
        }
        cx.emit(DismissEvent);
    }
}

impl EventEmitter<DismissEvent> for Askpass {}

impl Focusable for Askpass {
    fn focus_handle(&self, cx: &App) -> FocusHandle {
        self.answer.focus_handle(cx)
    }
}

impl Render for Askpass {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = Theme::of(cx).clone();
        let asked = self
            .prompt
            .as_ref()
            .map(|prompt| prompt.text.trim().to_owned())
            .unwrap_or_default();
        let dialog = Dialog {
            id: "askpass-dialog",
            wide: true,
            title: popover::dialog_title(&theme, "Connecting to a machine").into_any_element(),
            body: vec![
                div()
                    .text_style(TextStyle::Body)
                    .text_color(theme.text_muted)
                    .child(asked)
                    .into_any_element(),
                self.answer.clone().into_any_element(),
            ],
            answers: answers(
                &theme,
                "askpass",
                Some(Box::new(cx.listener(|_, _, _, cx| cx.emit(DismissEvent)))),
                "Continue",
                Box::new(cx.listener(|this, _, window, cx| this.answer(&AnswerPrompt, window, cx))),
            )
            .into_any_element(),
        }
        .show(
            &theme,
            window,
            cx.listener(|_, _, _, cx| cx.emit(DismissEvent)),
        );
        div().on_action(cx.listener(Self::answer)).child(dialog)
    }
}

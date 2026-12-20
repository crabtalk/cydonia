//! A question asked over the whole window, and the row of buttons that answers
//! a dialog or a panel.

use bezel::{
    gpui::{
        AnyElement, App, ClickEvent, Div, MouseDownEvent, SharedString, Window, div, prelude::*, px,
    },
    theme::{TextStyle, Theme, Typeset},
    ui::{
        popover,
        widgets::{Button, ButtonStyle, Buttons},
    },
};

/// How wide a wide dialog's card is.
const WIDE: f32 = 480.;

/// What a button does when pressed.
pub(crate) type Press = Box<dyn Fn(&ClickEvent, &mut Window, &mut App)>;

/// What a dialog's prominent answer does when pressed, by pointer or key.
pub(crate) type Answer = Box<dyn Fn(&(), &mut Window, &mut App)>;

/// A dialog over the whole window, on bezel's three-part dialog card: in a
/// window shorter than it, `title` and `answers` stay put and `body` scrolls.
pub(crate) struct Dialog {
    pub(crate) id: &'static str,
    /// [`WIDE`] across, rather than the card's own width.
    pub(crate) wide: bool,
    pub(crate) title: AnyElement,
    /// Stacked with a gap between each.
    pub(crate) body: Vec<AnyElement>,
    /// The buttons — see [`answers`].
    pub(crate) answers: AnyElement,
}

impl Dialog {
    /// The dialog over a scrim. A press on the scrim calls `dismiss`.
    pub(crate) fn show(
        self,
        theme: &Theme,
        window: &Window,
        dismiss: impl Fn(&MouseDownEvent, &mut Window, &mut App) + 'static,
    ) -> AnyElement {
        let body = div().flex().flex_col().gap(px(10.)).children(self.body);
        let scroll = SharedString::from(format!("{}-body", self.id));
        let card = popover::dialog(theme, scroll, self.title, body, self.answers)
            .when(self.wide, |card| card.w(px(WIDE)));
        popover::modal(
            self.id,
            window.viewport_size(),
            card.into_any_element(),
            dismiss,
        )
    }
}

/// A line of secondary text: under a dialog's title, beside its answers, after
/// a list row's name.
pub(crate) fn note(theme: &Theme, text: impl Into<SharedString>) -> Div {
    div()
        .text_style(TextStyle::Subheadline)
        .text_color(theme.text_muted)
        .child(text.into())
}

/// `lead` at the start, where there is one; then Cancel, where there is one,
/// and the prominent `answer` at the end, disabled where `on_answer` is
/// `None`. Ids are `(id, 0)` and `(id, 1)`.
pub(crate) fn answers(
    theme: &Theme,
    id: &'static str,
    lead: Option<AnyElement>,
    cancel: Option<Press>,
    answer: &'static str,
    on_answer: Option<Answer>,
) -> Div {
    div()
        .flex()
        .flex_row()
        .items_center()
        .justify_end()
        .gap(px(8.))
        .children(lead.map(|lead| div().mr_auto().child(lead)))
        .children(cancel.map(|cancel| {
            theme
                .button("Cancel", ButtonStyle::Secondary, None)
                .id((id, 0usize))
                .on_click(cancel)
        }))
        .child(
            Button::new((id, 1usize), answer)
                .button_style(ButtonStyle::Prominent)
                .when_some(on_answer, |button, on_answer| button.on_press(on_answer)),
        )
}

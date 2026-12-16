//! A question asked over the whole window, and the row of buttons that answers
//! a dialog or a panel.

use bezel::{
    gpui::{
        AnyElement, App, ClickEvent, Div, MouseDownEvent, SharedString, Window, div, prelude::*, px,
    },
    theme::Theme,
    ui::{
        popover,
        widgets::{ButtonStyle, Buttons},
    },
};

/// How wide a wide dialog's card is.
const WIDE: f32 = 480.;

/// What a button does when pressed.
pub(crate) type Press = Box<dyn Fn(&ClickEvent, &mut Window, &mut App)>;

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

/// Cancel, where there is one, then the prominent `answer`. Ids are `(id, 0)`
/// and `(id, 1)`.
pub(crate) fn answers(
    theme: &Theme,
    id: &'static str,
    cancel: Option<Press>,
    answer: &'static str,
    on_answer: Press,
) -> Div {
    div()
        .flex()
        .flex_row()
        .justify_end()
        .gap(px(8.))
        .children(cancel.map(|cancel| {
            theme
                .button("Cancel", ButtonStyle::Ghost, None)
                .id((id, 0usize))
                .on_click(cancel)
        }))
        .child(
            theme
                .button(answer, ButtonStyle::Prominent, None)
                .id((id, 1usize))
                .on_click(on_answer),
        )
}

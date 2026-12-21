//! A question asked over the whole window.

use bezel::{
    gpui::{AnyElement, App, MouseDownEvent, SharedString, Window, div, prelude::*, px},
    theme::Theme,
    ui::{popover, widgets},
};

/// How wide a wide dialog's card is.
const WIDE: f32 = 480.;

/// A dialog over the whole window, on bezel's three-part dialog card: in a
/// window shorter than it, `title` and `actions` stay put and `body` scrolls.
pub(crate) struct Dialog {
    pub(crate) id: &'static str,
    /// [`WIDE`] across, rather than the card's own width.
    pub(crate) wide: bool,
    pub(crate) title: AnyElement,
    /// Stacked with a gap between each.
    pub(crate) body: Vec<AnyElement>,
    /// The buttons: a [`popover::DialogActions`].
    pub(crate) actions: AnyElement,
}

impl Dialog {
    /// The dialog over a scrim. A press on the scrim calls `dismiss`.
    pub(crate) fn show(
        self,
        theme: &Theme,
        window: &mut Window,
        dismiss: impl Fn(&MouseDownEvent, &mut Window, &mut App) + 'static,
        cx: &mut App,
    ) -> AnyElement {
        let body = div()
            .flex()
            .flex_col()
            .gap(px(widgets::SECTION_GAP))
            .children(self.body);
        let scroll = SharedString::from(format!("{}-body", self.id));
        let card = popover::dialog(theme, scroll, self.title, body, self.actions, window, cx)
            .when(self.wide, |card| card.w(px(WIDE)));
        popover::modal(
            self.id,
            window.viewport_size(),
            card.into_any_element(),
            dismiss,
        )
    }
}

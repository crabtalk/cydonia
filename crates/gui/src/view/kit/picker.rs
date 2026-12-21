//! A picker over the window, as the search palette and the connect modal's
//! folders draw it: a scrim, and on it a frame holding bars (a query, a
//! header) over a list of rows, one of them selected.

use bezel::{
    gpui::{Div, ElementId, SharedString, Stateful, div, prelude::*, px},
    theme::{TextStyle, Theme, Typeset as _},
    ui::{
        cover,
        icons::{self, Icon},
        scroll,
    },
};

/// The frame's width.
pub(crate) const WIDTH: f32 = 560.;
/// The frame's height, at most.
pub(crate) const HEIGHT: f32 = 440.;

/// The scrim the frame sits on, under the window's top edge. It takes every
/// press and wheel over the window; its click is the caller's to dismiss on.
pub(crate) fn scrim(theme: &Theme, id: &'static str) -> Stateful<Div> {
    div()
        .id(id)
        .occlude()
        .absolute()
        .inset_0()
        .flex()
        .flex_col()
        .items_center()
        .pt(px(96.))
        .bg(theme.scrim())
        .child(cover::cover())
}

/// The frame, [`WIDTH`] wide and at most [`HEIGHT`] tall. A press inside it
/// does not reach the scrim.
pub(crate) fn frame(theme: &Theme, id: &'static str) -> Stateful<Div> {
    div()
        .id(id)
        .w(px(WIDTH))
        .max_h(px(HEIGHT))
        .flex()
        .flex_col()
        .rounded(px(Theme::panel_radius()))
        .border_1()
        .border_color(theme.border)
        .bg(theme.surface)
        .overflow_hidden()
        .on_click(|_, _, cx| cx.stop_propagation())
}

/// A bar across the top of the frame, `mark` before `content`, a hairline
/// under it.
pub(crate) fn bar(theme: &Theme, mark: Option<Icon>, content: impl IntoElement) -> Div {
    div()
        .flex_none()
        .flex()
        .flex_row()
        .items_center()
        .gap(px(8.))
        .px(px(14.))
        .py(px(10.))
        .border_b_1()
        .border_color(theme.border)
        .text_style(TextStyle::Body)
        .text_color(theme.text)
        .children(mark.map(|mark| {
            icons::icon(mark)
                .size(px(16.))
                .flex_none()
                .text_color(theme.text_faint)
        }))
        .child(div().flex_1().min_w_0().child(content))
}

/// The scrolling list the rows sit in.
pub(crate) fn rows(id: &'static str) -> Stateful<Div> {
    div()
        .id(id)
        .flex_1()
        .min_h_0()
        .min_w_0()
        .map(|el| scroll::scrolls(el, scroll::Axes::Vertical))
        .p(px(6.))
        .flex()
        .flex_col()
}

/// One pressable row, filled while `selected`.
pub(crate) fn row(theme: &Theme, id: impl Into<ElementId>, selected: bool) -> Stateful<Div> {
    let (active, hover) = (theme.element_active, theme.element_hover);
    div()
        .id(id)
        .flex()
        .flex_row()
        .items_center()
        .gap(px(10.))
        .px(px(8.))
        .py(px(6.))
        .rounded(px(Theme::control_radius()))
        .cursor_pointer()
        .when(selected, |el| el.bg(active))
        .when(!selected, |el| el.hover(|el| el.bg(hover)))
}

/// What the list says in place of rows.
pub(crate) fn note(theme: &Theme, note: impl Into<SharedString>) -> Div {
    div()
        .px(px(8.))
        .py(px(10.))
        .text_style(TextStyle::Subheadline)
        .text_color(theme.text_faint)
        .child(note.into())
}

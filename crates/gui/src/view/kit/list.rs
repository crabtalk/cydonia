//! The bordered list a dialog offers its choices in: rows split by hairlines,
//! each a leading mark, its name, then what is secondary about it
//! (`dialog::note`) or the controls that act on it.

use bezel::{
    gpui::{Div, prelude::*, px},
    theme::{TextStyle, Theme, Typeset},
    ui::widgets::Scaffolding,
};

const ROW_HEIGHT: f32 = 28.;
const CONTROLS_HEIGHT: f32 = 36.;
const ROW_INSET: f32 = 10.;
const CONTROLS_GAP: f32 = 10.;

/// The list's frame. Its rows are [`row`]s or [`controls`].
pub(crate) fn inset(theme: &Theme) -> Div {
    theme.group_box().rounded(px(Theme::button_radius()))
}

/// One pressable row, a hairline over it unless it is the `first`.
pub(crate) fn row(theme: &Theme, first: bool) -> Div {
    let hover = theme.element_hover;
    line(theme, first)
        .h(px(ROW_HEIGHT))
        .cursor_pointer()
        .hover(move |row| row.bg(hover))
}

/// One row carrying controls of its own, a hairline over it unless it is the
/// `first`.
pub(crate) fn controls(theme: &Theme, first: bool) -> Div {
    line(theme, first)
        .h(px(CONTROLS_HEIGHT))
        .gap(px(CONTROLS_GAP))
}

fn line(theme: &Theme, first: bool) -> Div {
    theme
        .card_row(first)
        .py_0()
        .px(px(ROW_INSET))
        .text_style(TextStyle::Body)
        .text_color(theme.text)
}

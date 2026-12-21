//! The bubble a person's words sit in: a message in the transcript, and a
//! follow-up in an article's comment thread.

use bezel::{
    gpui::{Div, div, prelude::*, px},
    theme::{self, TextStyle, Theme, Typeset},
};

/// The bubble, at the width a message takes, on the right of its column.
pub fn bubble(theme: &Theme) -> Div {
    div()
        .self_end()
        .max_w(px(440.))
        .px(px(13.))
        .py(px(7.))
        .rounded(px(Theme::surface_radius()))
        // The corner toward the column's edge it stands against: its tail.
        .rounded_br(px(4.))
        .border_1()
        .border_color(theme.border_strong)
        .bg(theme::user_bubble_bg())
        .text_style(TextStyle::Body)
        .text_color(theme.text)
}

//! Labelled fields, as the board dialogs ask for a name and a key and the
//! agent modal for an identity's.

use bezel::{
    gpui::{AnyElement, App, AppContext as _, Div, Entity, SharedString, div, prelude::*, px},
    theme::{ControlSize, TextStyle, Theme, Typeset},
    ui::input::TextField,
};

/// How wide a field's label runs, so the fields in one form start on one edge.
const LABEL_WIDTH: f32 = 34.;
/// How wide the labels of a wide dialog's form run.
pub(crate) const WIDE_LABEL: f32 = 72.;
/// The side of the square a form's [`preview`] is drawn in.
pub(crate) const PREVIEW_SIZE: f32 = 48.;
/// The room above and below a [`preview`].
const PREVIEW_PAD: f32 = 16.;

/// A field claiming `context`, holding `content`.
pub(crate) fn field(
    context: &'static str,
    content: impl Into<SharedString>,
    placeholder: &'static str,
    cx: &mut App,
) -> Entity<TextField> {
    let field = cx.new(|cx| {
        TextField::new(cx)
            .with_key_context(context)
            .with_placeholder(placeholder)
    });
    field.update(cx, |field, cx| field.set_content(content.into(), cx));
    field
}

/// An empty field claiming `context` whose content is drawn hidden: a
/// password or a one-time code.
pub(crate) fn secret(context: &'static str, cx: &mut App) -> Entity<TextField> {
    cx.new(|cx| {
        TextField::new(cx)
            .with_key_context(context)
            .with_secure(true)
    })
}

/// `field` with `label` before it.
pub(crate) fn row(theme: &Theme, label: &str, field: Entity<TextField>) -> AnyElement {
    labelled(theme, LABEL_WIDTH, label, field)
}

/// `field` with `label` before it in a column `width` across, level with a
/// control at the top of `field`.
pub(crate) fn labelled(
    theme: &Theme,
    width: f32,
    label: &str,
    field: impl IntoElement,
) -> AnyElement {
    div()
        .flex()
        .flex_row()
        .items_start()
        .gap(px(8.))
        .child(
            div()
                .flex_none()
                .w(px(width))
                .h(px(ControlSize::Regular.height()))
                .flex()
                .items_center()
                .text_style(TextStyle::Caption)
                .text_color(theme.text_muted)
                .child(label.to_owned()),
        )
        .child(div().flex_1().min_w_0().child(field))
        .into_any_element()
}

/// What the form makes, centred over its fields, with `caption` under it.
pub(crate) fn preview(mark: impl IntoElement, caption: Option<impl IntoElement>) -> Div {
    div()
        .flex()
        .flex_col()
        .items_center()
        .gap(px(4.))
        .py(px(PREVIEW_PAD))
        .child(mark)
        .children(caption)
}

/// Why the form was refused.
pub(crate) fn error(theme: &Theme, why: SharedString) -> Div {
    div()
        .text_style(TextStyle::Caption)
        .text_color(theme.danger)
        .child(why)
}

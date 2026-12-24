//! Labelled fields, as the board dialogs ask for a name and a key and the
//! agent modal for an identity's.

use bezel::{
    gpui::{
        AnyElement, App, AppContext as _, Div, Entity, MouseButton, SharedString, div, prelude::*,
        px,
    },
    theme::{ControlSize, TextStyle, Theme, Typeset},
    ui::{
        icons::glyph,
        input::{TextField, Trailing},
        tooltip::{Tooltip, TooltipExt as _},
        widgets::{ButtonStyle, Buttons, Scaffolding as _},
    },
};
use std::rc::Rc;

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

/// An empty field claiming `context`, drawn without a box: a row of a
/// [`section`].
#[cfg(unix)]
pub(crate) fn row_field(
    context: &'static str,
    placeholder: &'static str,
    cx: &mut App,
) -> Entity<TextField> {
    cx.new(|cx| {
        TextField::new(cx)
            .with_key_context(context)
            .with_placeholder(placeholder)
            .with_frame(false)
    })
}

/// An empty field claiming `context`, in a box where `frame`, whose content is drawn hidden, a password or a one-time
/// code, with a button at its trailing edge that shows and hides it.
/// `tips` name it, showing first.
pub(crate) fn secret(
    context: &'static str,
    frame: bool,
    tips: [&'static str; 2],
    cx: &mut App,
) -> Entity<TextField> {
    let field = cx.new(|cx| {
        TextField::new(cx)
            .with_key_context(context)
            .with_secure(true)
            .with_frame(frame)
    });
    let weak = field.downgrade();
    let reveal: Trailing = Rc::new(move |field: &TextField, _, cx: &mut App| {
        let [show, hide] = tips;
        let (mark, tip) = match field.secure() {
            true => (glyph::Eye, show),
            false => (glyph::EyeOff, hide),
        };
        let line = px(TextStyle::Body.painted_line_height());
        let weak = weak.clone();
        Theme::of(cx)
            .icon_button(mark, ButtonStyle::Ghost, None)
            .id("secret-reveal")
            .w(line)
            .h(line)
            .min_h(line)
            .with_tooltip(move |window, cx| Tooltip::text(tip, window, cx))
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_click(move |_, _, cx| {
                let _ = weak.update(cx, |field, cx| field.set_secure(!field.secure(), cx));
            })
            .into_any_element()
    });
    field.update(cx, |field, cx| field.set_trailing(Some(reveal), cx));
    field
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

/// A row's title over a line of explanation, filling the row's free width.
/// `truncate` holds the line to one.
pub(crate) fn titled(
    theme: &Theme,
    title: impl Into<SharedString>,
    blurb: impl IntoElement,
    truncate: bool,
) -> Div {
    div()
        .flex_1()
        .min_w_0()
        .flex()
        .flex_col()
        .child(theme.row_title(title))
        .child(
            div()
                .mt(px(4.))
                .when(truncate, |el| el.truncate())
                .text_style(TextStyle::Subheadline)
                .text_color(theme.text_muted)
                .child(blurb),
        )
}

/// What the form makes, centred over its fields.
pub(crate) fn preview(mark: impl IntoElement) -> Div {
    div()
        .flex()
        .flex_col()
        .items_center()
        .py(px(PREVIEW_PAD))
        .child(mark)
}

/// A grouped form's section: `header` over a card of `rows`, each a
/// `bezel` card row (`Scaffolding::card_row`). `first` for the section that
/// opens the form. Sections are stacked 10pt apart.
#[cfg(unix)]
pub(crate) fn section(
    theme: &Theme,
    header: Option<SharedString>,
    first: bool,
    rows: impl IntoElement,
) -> AnyElement {
    div()
        .flex()
        .flex_col()
        .children(header.map(|header| theme.section_header(header, first)))
        .child(
            theme
                .group_box()
                .text_style(TextStyle::Body)
                .text_color(theme.text)
                .child(rows),
        )
        .into_any_element()
}

/// Why the form was refused.
pub(crate) fn error(theme: &Theme, why: SharedString) -> Div {
    div()
        .text_style(TextStyle::Caption)
        .text_color(theme.danger)
        .child(why)
}

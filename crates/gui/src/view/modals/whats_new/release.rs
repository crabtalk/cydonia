//! The latest release's notes. Rewritten, [`VERSION`] included, for a release
//! that has something to show; a release that leaves this file alone raises
//! nothing on launch.

use bezel::{
    gpui::{Context, Div, Hsla, Task, Window, div, prelude::*, px, relative},
    theme::{TextStyle, Theme, Typeset},
    ui::icons,
};
use std::{cmp::Ordering, time::Duration};

/// The release these notes are for.
pub(crate) const VERSION: &str = "0.2.21";

/// Each page's line under the title, in page order.
pub(super) const HEADLINES: [&str; 2] = [
    "Connect to a server over ssh from the projects menu. Cydonia puts its own server there and opens the folder you pick.",
    "The server's project sits on the left beside yours, under a server icon. Its sessions, boards and terminals open here and run there.",
];

/// The server connected to, and the folder opened on it.
const TARGET: &str = "dev@build-box";
const HOST: &str = "build-box";
const FOLDER: &str = "~/repos/api";

/// What the connection does, in turn, before the folder is picked.
const STEPS: [&str; 4] = [
    "Connecting to build-box",
    "Checking the server",
    "Uploading the server",
    "Starting the server",
];

/// The server's project's entries: each one's mark, name and what it is
/// doing there.
const ENTRIES: [(&[u8], &str, &str); 3] = [
    (
        icons::glyph::Bot,
        "Fix the login redirect",
        "@claude is editing src/auth.rs on build-box",
    ),
    (
        icons::glyph::SquareKanban,
        "Roadmap",
        "Cards the agents on build-box pick up",
    ),
    (
        icons::glyph::SquareTerminal,
        "cargo test",
        "Running in ~/repos/api on build-box",
    ),
];

/// How long a step holds before the next.
const STEP: Duration = Duration::from_millis(1400);

/// How tall each page's picture stands.
const PICTURE_HEIGHT: f32 = 168.;

/// What follows the headline: the page's picture, stepped through in turn.
pub(super) struct Body {
    /// Which of [`HEADLINES`]' pages is shown.
    pub(super) page: usize,
    /// How many steps the pictures have taken; each page reads its own step
    /// from it.
    at: usize,
    _loop: Task<()>,
}

impl Body {
    pub(super) fn new(cx: &mut Context<Self>) -> Self {
        let _loop = cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(STEP).await;
                let stepped = this.update(cx, |this, cx| {
                    this.at = this.at.wrapping_add(1);
                    cx.notify();
                });
                if stepped.is_err() {
                    return;
                }
            }
        });
        Self {
            page: 0,
            at: 0,
            _loop,
        }
    }
}

impl Render for Body {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = Theme::of(cx).clone();
        let picture = match self.page {
            0 => connect(self.at % (STEPS.len() + 2), &theme),
            _ => project(self.at % ENTRIES.len(), &theme),
        };
        div().py_2().child(picture)
    }
}

/// The frame both pictures are drawn in.
fn picture(theme: &Theme) -> Div {
    div()
        .relative()
        .w(relative(1.))
        .h(px(PICTURE_HEIGHT))
        .overflow_hidden()
        .rounded(px(8.))
        .border_1()
        .border_color(theme.border)
        .bg(theme.content_bg())
}

/// A small card on a picture.
fn card(theme: &Theme) -> Div {
    div()
        .flex()
        .flex_col()
        .gap(px(6.))
        .p(px(10.))
        .rounded(px(8.))
        .border_1()
        .border_color(theme.border)
        .bg(theme.surface_card)
}

/// The connect window in miniature at `step`: the target typed, each of
/// [`STEPS`] ticked off up to `step`, then the folder picked.
fn connect(step: usize, theme: &Theme) -> Div {
    let field = div()
        .px(px(6.))
        .py(px(3.))
        .rounded(px(5.))
        .border_1()
        .border_color(theme.border)
        .text_style(TextStyle::Caption)
        .text_color(theme.text)
        .child(TARGET);
    let steps = STEPS.iter().enumerate().map(|(at, label)| {
        let (mark, ink): (Div, Hsla) = match at.cmp(&step) {
            Ordering::Less => (
                div().child(
                    icons::icon(icons::glyph::Check)
                        .size(px(10.))
                        .text_color(theme.success),
                ),
                theme.text_muted,
            ),
            Ordering::Equal => (
                div().size(px(6.)).rounded_full().bg(theme.accent),
                theme.text,
            ),
            Ordering::Greater => (div(), theme.text_faint),
        };
        div()
            .flex()
            .flex_row()
            .items_center()
            .gap(px(6.))
            .text_style(TextStyle::Caption)
            .text_color(ink)
            .child(
                div()
                    .size(px(10.))
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(mark),
            )
            .child(*label)
    });
    let opened = step >= STEPS.len();
    let folder = row(
        icons::glyph::Folder,
        FOLDER,
        opened.then_some("Open"),
        opened,
        theme,
    );
    picture(theme).flex().items_center().justify_center().child(
        card(theme)
            .w(px(260.))
            .gap(px(4.))
            .child(
                div()
                    .text_style(TextStyle::Caption)
                    .text_color(theme.text)
                    .child(format!("Connect to {TARGET}")),
            )
            .child(field)
            .children(steps)
            .child(folder),
    )
}

/// The sidebar in miniature at `step`: this machine's project, then the
/// server's under its server icon with its entries, the `step`th lit, beside
/// that entry's card.
fn project(step: usize, theme: &Theme) -> Div {
    let rail =
        div()
            .w(px(168.))
            .h_full()
            .flex()
            .flex_col()
            .gap(px(2.))
            .p(px(8.))
            .border_r_1()
            .border_color(theme.border)
            .child(row(icons::glyph::Folder, "cydonia", None, false, theme))
            .child(row(icons::glyph::Server, "api", Some(HOST), false, theme))
            .children(ENTRIES.iter().enumerate().map(|(at, (glyph, name, _))| {
                row(glyph, name, None, at == step, theme).ml(px(12.))
            }));
    let (glyph, name, doing) = ENTRIES[step];
    let card = card(theme)
        .w(px(200.))
        .child(
            div()
                .flex()
                .flex_row()
                .items_center()
                .gap(px(6.))
                .text_style(TextStyle::Caption)
                .text_color(theme.text)
                .child(icons::icon(glyph).size(px(14.)).text_color(theme.accent))
                .child(name),
        )
        .child(
            div()
                .flex()
                .flex_row()
                .items_center()
                .gap(px(4.))
                .text_style(TextStyle::Caption)
                .text_color(theme.text_muted)
                .child(
                    icons::icon(icons::glyph::Server)
                        .size(px(11.))
                        .text_color(theme.text_muted),
                )
                .child(HOST),
        )
        .child(
            div()
                .text_style(TextStyle::Caption)
                .text_color(theme.text_muted)
                .child(doing),
        );
    picture(theme).flex().flex_row().child(rail).child(
        div()
            .flex_1()
            .flex()
            .items_center()
            .justify_center()
            .child(card),
    )
}

/// One row of a menu: its mark, its name and what it is, lit where `lit`.
fn row(
    glyph: &'static [u8],
    name: &'static str,
    about: Option<&'static str>,
    lit: bool,
    theme: &Theme,
) -> Div {
    let ink: Hsla = match lit {
        true => theme.text,
        false => theme.text_muted,
    };
    div()
        .flex()
        .flex_row()
        .items_center()
        .gap(px(6.))
        .px(px(6.))
        .py(px(3.))
        .rounded(px(5.))
        .when(lit, |row| row.bg(theme.element_hover))
        .text_style(TextStyle::Caption)
        .child(icons::icon(glyph).size(px(12.)).text_color(ink))
        .child(div().flex_1().truncate().text_color(ink).child(name))
        .children(about.map(|about| div().text_color(theme.text_muted).child(about)))
}

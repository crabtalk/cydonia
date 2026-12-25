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
pub(crate) const VERSION: &str = "0.2.22";

/// Each page's line under the title, in page order.
pub(super) const HEADLINES: [&str; 2] = [
    "Add an MCP server by its URL in Settings › MCP. You sign in once, and the agents in your sessions use its tools.",
    "A server's apps open in a tab or in a session. Pick something in one, and send it to an agent from there.",
];

/// The server added, and the app it brings.
const SERVER: &str = "Tracker";
const URL: &str = "https://tracker.example/mcp";

/// What adding the server does, in turn, before its app is listed.
const STEPS: [&str; 3] = [
    "Connecting to Tracker",
    "Signing in with your browser",
    "12 tools for your agents",
];

/// The issues on the app's page: each one's key and title.
const ISSUES: [(&str, &str); 3] = [
    ("ENG-41", "Slow search on mobile"),
    ("ENG-42", "Login redirect loops"),
    ("ENG-43", "Export misses a column"),
];

/// Which of [`ISSUES`] is picked, the message the page writes for it, and the
/// agent it is sent to.
const PICKED: usize = 1;
const MESSAGE: &str = "Fix ENG-42: login redirect loops";
const AGENT: &str = "@claude";

/// The steps of the app's picture: the page as it opens, then the issue
/// picked, the message written and the agent working on it.
const PICK: usize = 1;
const WRITE: usize = 2;
const WORK: usize = 3;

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
            _ => app(self.at % (WORK + 2), &theme),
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

/// The Add MCP server window in miniature at `step`: the URL typed, each of
/// [`STEPS`] ticked off up to `step`, then the server's app listed.
fn connect(step: usize, theme: &Theme) -> Div {
    let field = div()
        .px(px(6.))
        .py(px(3.))
        .rounded(px(5.))
        .border_1()
        .border_color(theme.border)
        .text_style(TextStyle::Caption)
        .text_color(theme.text)
        .child(URL);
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
    let listed = row(icons::glyph::Blocks, SERVER, Some("In Apps"), true, theme)
        // Keeps its room while hidden, so the card holds still.
        .when(!opened, |row| row.invisible());
    picture(theme).flex().items_center().justify_center().child(
        card(theme)
            .w(px(260.))
            .gap(px(4.))
            .child(
                div()
                    .text_style(TextStyle::Caption)
                    .text_color(theme.text)
                    .child("Add MCP server"),
            )
            .child(field)
            .children(steps)
            .child(listed),
    )
}

/// The window in miniature at `step`: the sidebar with the server's app and an
/// agent, beside the app's page, where an issue is picked and sent to the
/// agent.
fn app(step: usize, theme: &Theme) -> Div {
    let working = step >= WORK;
    let heading = |name: &'static str| {
        div()
            .px(px(6.))
            .pt(px(4.))
            .text_style(TextStyle::Caption)
            .text_color(theme.text_faint)
            .child(name)
    };
    let rail = div()
        .w(px(150.))
        .h_full()
        .flex_none()
        .flex()
        .flex_col()
        .gap(px(2.))
        .p(px(8.))
        .border_r_1()
        .border_color(theme.border)
        .child(heading("Apps"))
        .child(row(icons::glyph::Blocks, SERVER, None, false, theme))
        .child(row(icons::glyph::AppWindow, "Issues", None, true, theme).ml(px(12.)))
        .child(heading("Agents"))
        .child(row(
            icons::glyph::Bot,
            AGENT,
            working.then_some("Working"),
            false,
            theme,
        ));
    let issues = ISSUES.iter().enumerate().map(|(at, (key, title))| {
        row(
            icons::glyph::CircleDot,
            title,
            Some(key),
            at == PICKED && step >= PICK,
            theme,
        )
    });
    let written = step == WRITE;
    // Keeps its room while hidden, so the issues hold still.
    let message = div()
        .flex()
        .flex_col()
        .gap(px(6.))
        .p(px(8.))
        .border_t_1()
        .border_color(theme.border)
        .text_style(TextStyle::Caption)
        .when(!written, |message| message.invisible())
        .child(div().text_color(theme.text).child(MESSAGE))
        .child(
            div()
                .flex()
                .items_center()
                .justify_end()
                .gap(px(8.))
                .child(div().text_color(theme.text_muted).child(AGENT))
                .child(
                    div()
                        .px(px(8.))
                        .py(px(2.))
                        .rounded(px(5.))
                        .bg(theme.accent)
                        .text_color(theme.on_accent)
                        .child("Send"),
                ),
        );
    picture(theme).flex().flex_row().child(rail).child(
        div()
            .flex_1()
            .min_w_0()
            .h_full()
            .flex()
            .flex_col()
            .justify_between()
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(2.))
                    .p(px(8.))
                    .children(issues),
            )
            .child(message),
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

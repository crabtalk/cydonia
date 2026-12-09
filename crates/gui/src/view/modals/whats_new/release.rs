//! The latest release's notes. Rewritten, [`VERSION`] included, for a release
//! that has something to show; a release that leaves this file alone raises
//! nothing on launch.

use bezel::{
    gpui::{Context, Div, Hsla, Task, Window, div, prelude::*, px, relative},
    theme::{TextStyle, Theme, Typeset},
    ui::icons,
};
use std::time::Duration;

/// The release these notes are for.
pub(crate) const VERSION: &str = "0.2.18";

/// Each page's line under the title, in page order.
pub(super) const HEADLINES: [&str; 2] = [
    "Each agent is one row on the left: click it for its current session, and switch to its others from the session's title.",
    "Type @ for an agent and # for an entry or a card. Each agent numbers its own sessions, so its third is @claude#3.",
];

/// The agents on the rail, by name.
const AGENTS: [&str; 3] = ["Claude", "Codex", "Reviewer"];

/// The lit agent's sessions under its title, newest first.
const SESSIONS: [(&str, &str); 3] = [
    ("Fix the login redirect", "@claude#3"),
    ("Release notes", "@claude#2"),
    ("Set up the board", "@claude#1"),
];

/// One row a picker lists: its mark, its name and what it is.
type Listed = (&'static [u8], &'static str, &'static str);

/// What the picker shows at each step: the text typed, and its rows.
const TYPED: [(&str, &[Listed]); 3] = [
    (
        "@cl",
        &[
            (icons::glyph::Bot, "Claude", "@claude"),
            (icons::glyph::Bot, "Claude Review", "@claude-review"),
        ],
    ),
    (
        "@claude#",
        &[
            (
                icons::glyph::MessageSquare,
                "Fix the login redirect",
                "@claude#3",
            ),
            (icons::glyph::MessageSquare, "Release notes", "@claude#2"),
        ],
    ),
    (
        "#14",
        &[
            (icons::glyph::FileText, "Roadmap", "#14"),
            (icons::glyph::Kanban, "Ship the beta", "DEV-142"),
            (icons::glyph::Hash, "#142", "Plain text"),
        ],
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
            0 => rail(self.at % SESSIONS.len(), &theme),
            _ => picker(self.at % TYPED.len(), &theme),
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

/// The rail in miniature at `step`: the agents, the first lit, beside its
/// session's title with the menu of its sessions open, `step`'s highlighted.
fn rail(step: usize, theme: &Theme) -> Div {
    let marks = [theme.accent, theme.success, theme.warning];
    let agents = div()
        .w(px(124.))
        .h_full()
        .flex()
        .flex_col()
        .gap(px(2.))
        .p(px(8.))
        .border_r_1()
        .border_color(theme.border)
        .child(
            div()
                .px(px(6.))
                .pb(px(4.))
                .text_style(TextStyle::Caption)
                .text_color(theme.text_muted)
                .child("Agents"),
        )
        .children(
            AGENTS
                .iter()
                .zip(marks)
                .enumerate()
                .map(|(at, (name, mark))| {
                    div()
                        .flex()
                        .flex_row()
                        .items_center()
                        .gap(px(6.))
                        .px(px(6.))
                        .py(px(3.))
                        .rounded(px(6.))
                        .when(at == 0, |row| row.bg(theme.element_active))
                        .text_style(TextStyle::Caption)
                        .text_color(match at == 0 {
                            true => theme.text,
                            false => theme.text_muted,
                        })
                        .child(div().size(px(10.)).rounded_full().bg(mark))
                        .child(*name)
                }),
        );
    let (title, _) = SESSIONS[step];
    let menu = div()
        .w(px(196.))
        .flex()
        .flex_col()
        .p(px(4.))
        .rounded(px(8.))
        .border_1()
        .border_color(theme.border)
        .bg(theme.surface_card)
        .child(row(icons::glyph::Plus, "New session", None, false, theme))
        .child(div().my(px(3.)).h(px(1.)).bg(theme.border))
        .children(SESSIONS.iter().enumerate().map(|(at, (name, number))| {
            row(icons::glyph::Check, name, Some(number), at == step, theme)
        }));
    let pane = div()
        .flex_1()
        .flex()
        .flex_col()
        .gap(px(6.))
        .p(px(10.))
        .child(
            div()
                .flex()
                .flex_row()
                .items_center()
                .gap(px(4.))
                .text_style(TextStyle::Caption)
                .text_color(theme.text)
                .child(title)
                .child(
                    icons::icon(icons::glyph::ChevronDown)
                        .size(px(12.))
                        .text_color(theme.text_muted),
                ),
        )
        .child(menu);
    picture(theme).flex().flex_row().child(agents).child(pane)
}

/// The pickers in miniature at `step`: what was typed, and the rows it lists,
/// the first highlighted.
fn picker(step: usize, theme: &Theme) -> Div {
    let (typed, rows) = TYPED[step];
    let line = div()
        .flex()
        .flex_row()
        .items_center()
        .gap(px(4.))
        .text_style(TextStyle::Caption)
        .text_color(theme.text)
        .child("Ask")
        .child(div().text_color(theme.accent).child(typed))
        .child(div().w(px(1.)).h(px(12.)).bg(theme.text));
    let menu = div()
        .w(px(260.))
        .flex()
        .flex_col()
        .p(px(4.))
        .rounded(px(8.))
        .border_1()
        .border_color(theme.border)
        .bg(theme.surface_card)
        .children(
            rows.iter()
                .enumerate()
                .map(|(at, (glyph, name, about))| row(glyph, name, Some(about), at == 0, theme)),
        );
    picture(theme)
        .flex()
        .flex_col()
        .gap(px(8.))
        .px(px(24.))
        .pt(px(22.))
        .child(line)
        .child(menu)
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

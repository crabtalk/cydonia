//! The latest release's notes. Rewritten, [`VERSION`] included, for a release
//! that has something to show; a release that leaves this file alone raises
//! nothing on launch.

use artifact::table::Range;
use bezel::{
    gpui::{Context, Div, Hsla, Task, Window, div, prelude::*, px, relative},
    theme::{TextStyle, Theme, Typeset},
    ui::icons,
};
use std::time::Duration;

/// The release these notes are for.
pub(crate) const VERSION: &str = "0.2.19";

/// Each page's line under the title, in page order.
pub(super) const HEADLINES: [&str; 2] = [
    "Put agents in teams on the left. Each team has an icon and a description, and its sessions know their teammates.",
    "A table is laid out as a sheet, with more sheets under it, and agents read and write its cells as ranges such as B2:C3.",
];

/// The teams on the rail: each one's mark, name, description and agents.
const TEAMS: [(&[u8], &str, &str, &[&str]); 2] = [
    (
        icons::glyph::Rocket,
        "Launch",
        "Ships the web app: builds features and reviews them before they merge.",
        &["Claude", "Reviewer"],
    ),
    (
        icons::glyph::Megaphone,
        "Outreach",
        "Finds leads and writes to them.",
        &["Codex", "Writer"],
    ),
];

/// The sheet's columns, with their letters, and its rows.
const HEADERS: [&str; 3] = ["Company", "Stage", "Owner"];
const ROWS: [[&str; 3]; 4] = [
    ["Acme", "Lead", "@codex"],
    ["Globex", "Call", "@writer"],
    ["Initech", "Lead", "@codex"],
    ["Umbrella", "Won", "@writer"],
];

/// The sheets under the grid; the second is shown.
const SHEETS: [&str; 2] = ["Leads", "Q4"];

/// The ranges linked in turn, on sheet 2 of table #12.
const RANGES: [Range; 3] = [
    Range {
        columns: Some((0, 0)),
        rows: Some((0, 0)),
    },
    Range {
        columns: Some((1, 2)),
        rows: Some((1, 2)),
    },
    Range {
        columns: Some((1, 1)),
        rows: None,
    },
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
            0 => teams(self.at % TEAMS.len(), &theme),
            _ => sheet(self.at % RANGES.len(), &theme),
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

/// The rail in miniature at `step`: each team under its mark and name with
/// its agents, the `step`th lit, beside that team's card.
fn teams(step: usize, theme: &Theme) -> Div {
    let marks = [theme.accent, theme.success, theme.warning, theme.danger];
    let rail = div()
        .w(px(132.))
        .h_full()
        .flex()
        .flex_col()
        .gap(px(2.))
        .p(px(8.))
        .border_r_1()
        .border_color(theme.border)
        .children(
            TEAMS
                .iter()
                .enumerate()
                .map(|(at, (glyph, name, _, agents))| {
                    let lit = at == step;
                    div()
                        .flex()
                        .flex_col()
                        .gap(px(2.))
                        .child(row(glyph, name, None, lit, theme))
                        .children(agents.iter().enumerate().map(|(ix, agent)| {
                            div()
                                .flex()
                                .flex_row()
                                .items_center()
                                .gap(px(6.))
                                .pl(px(18.))
                                .py(px(2.))
                                .text_style(TextStyle::Caption)
                                .text_color(theme.text_muted)
                                .child(
                                    div()
                                        .size(px(8.))
                                        .rounded_full()
                                        .bg(marks[(at * 2 + ix) % marks.len()]),
                                )
                                .child(*agent)
                        }))
                }),
        );
    let (glyph, name, description, agents) = TEAMS[step];
    let teammates: Vec<String> = agents
        .iter()
        .map(|agent| format!("@{}", agent.to_lowercase()))
        .collect();
    let card = div()
        .w(px(220.))
        .flex()
        .flex_col()
        .gap(px(6.))
        .p(px(10.))
        .rounded(px(8.))
        .border_1()
        .border_color(theme.border)
        .bg(theme.surface_card)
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
                .text_style(TextStyle::Caption)
                .text_color(theme.text_muted)
                .child(description),
        )
        .child(
            div()
                .text_style(TextStyle::Caption)
                .text_color(theme.accent)
                .child(teammates.join("  ")),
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

/// The sheet in miniature at `step`: letters over its columns, numbers
/// beside its rows, `step`'s range selected and its link over the grid, and
/// the sheets under it.
fn sheet(step: usize, theme: &Theme) -> Div {
    let range = RANGES[step];
    let (first, last) = range.columns.unwrap_or((0, HEADERS.len() as u32 - 1));
    let (top, bottom) = range.rows.unwrap_or((0, ROWS.len() as u32 - 1));
    let link = format!("#12/2!{range}");
    let gutter = px(22.);
    let width = px(76.);
    let band = |label: String, selected: bool| {
        div()
            .flex()
            .items_center()
            .justify_center()
            .text_style(TextStyle::Caption)
            .text_color(match selected {
                true => theme.accent,
                false => theme.text_faint,
            })
            .when(selected, |cell| cell.bg(theme.accent.opacity(0.14)))
            .child(label)
    };
    let letters = div()
        .flex()
        .flex_row()
        .h(px(16.))
        .border_b_1()
        .border_color(theme.border)
        .child(div().w(gutter))
        .children((0..HEADERS.len()).map(|column| {
            band(
                Range::letter(column as u32),
                (first..=last).contains(&(column as u32)),
            )
            .w(width)
        }));
    let line = |number: String, selected: bool, cells: Vec<Div>| {
        div()
            .flex()
            .flex_row()
            .h(px(18.))
            .border_b_1()
            .border_color(theme.border.opacity(0.6))
            .child(band(number, selected).w(gutter))
            .children(cells)
    };
    let cell = |text: &'static str, selected: bool, header: bool| {
        div()
            .w(width)
            .px(px(6.))
            .flex()
            .items_center()
            .truncate()
            .text_style(TextStyle::Caption)
            .text_color(match header {
                true => theme.text_muted,
                false => theme.text,
            })
            .when(selected, |cell| cell.bg(theme.accent.opacity(0.12)))
            .child(text)
    };
    let header = line(
        String::new(),
        false,
        HEADERS.iter().map(|name| cell(name, false, true)).collect(),
    );
    let rows = ROWS.iter().enumerate().map(|(at, values)| {
        let selected = (top..=bottom).contains(&(at as u32));
        line(
            (at + 1).to_string(),
            selected,
            values
                .iter()
                .enumerate()
                .map(|(column, value)| {
                    let column = column as u32;
                    cell(value, selected && (first..=last).contains(&column), false)
                })
                .collect(),
        )
    });
    let tabs = div()
        .flex()
        .flex_row()
        .items_center()
        .gap(px(4.))
        .px(px(6.))
        .h(px(22.))
        .border_t_1()
        .border_color(theme.border)
        .child(
            icons::icon(icons::glyph::Plus)
                .size(px(10.))
                .text_color(theme.text_muted),
        )
        .children(SHEETS.iter().enumerate().map(|(at, name)| {
            let front = at == 1;
            div()
                .px(px(8.))
                .py(px(1.))
                .rounded(px(4.))
                .text_style(TextStyle::Caption)
                .when(front, |tab| tab.bg(theme.element_active))
                .text_color(match front {
                    true => theme.text,
                    false => theme.text_muted,
                })
                .child(*name)
        }));
    let chip = div()
        .absolute()
        .top(px(8.))
        .right(px(10.))
        .flex()
        .flex_row()
        .items_center()
        .gap(px(4.))
        .px(px(6.))
        .py(px(2.))
        .rounded(px(5.))
        .bg(theme.accent.opacity(0.12))
        .text_style(TextStyle::Caption)
        .text_color(theme.accent)
        .child(
            icons::icon(icons::glyph::Link)
                .size(px(11.))
                .text_color(theme.accent),
        )
        .child(link);
    picture(theme)
        .flex()
        .flex_col()
        .child(
            div()
                .flex_1()
                .flex()
                .flex_col()
                .child(letters)
                .child(header)
                .children(rows),
        )
        .child(tabs)
        .child(chip)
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

//! The latest release's notes. Rewritten, [`VERSION`] included, for a release
//! that has something to show; a release that leaves this file alone raises
//! nothing on launch.

use crate::{
    model::workspace::Workspace,
    view::{
        canvas::chrome::{CanvasTool, NOTE_COLOR, TOOLS},
        window::root::NewCanvas,
    },
};
use bezel::{
    gpui::{Context, Div, Entity, Hsla, Subscription, Task, Window, div, prelude::*, px, relative},
    theme::{TextStyle, Theme, Typeset},
    ui::{
        icons,
        widgets::{ButtonStyle, Buttons},
    },
};
use std::time::Duration;

/// The release these notes are for.
pub(crate) const VERSION: &str = "0.2.15";

/// Each page's line under the title, in page order.
pub(super) const HEADLINES: [&str; 2] = [
    "Canvases are whiteboards: put down notes, shapes, arrows and frames from the dock, and give any card an outline. Agents draw them too.",
    "Export a design, or one artboard, as a folder, a ZIP, one HTML page or a PDF, and a table as an Excel workbook.",
];

/// The tools the whiteboard puts its pieces down with, in the order it does;
/// a step past the last shows them all under Select.
const PLACED: [CanvasTool; 4] = [
    CanvasTool::Note,
    CanvasTool::Shape,
    CanvasTool::Arrow,
    CanvasTool::Frame,
];

/// What a design is written out as, in the order the exports light up.
const PACKAGES: [(&str, &[u8]); 4] = [
    ("Folder", icons::glyph::Folder),
    ("ZIP", icons::glyph::FileArchive),
    ("HTML", icons::glyph::FileCode),
    ("PDF", icons::glyph::FileText),
];

/// How long a step holds before the next.
const STEP: Duration = Duration::from_millis(1200);

/// How tall each page's picture stands.
const PICTURE_HEIGHT: f32 = 168.;

/// What follows the headline: the page's picture, stepped through in turn, and
/// for the whiteboard the way to make a canvas.
pub(super) struct Body {
    workspace: Entity<Workspace>,
    /// Which of [`HEADLINES`]' pages is shown.
    pub(super) page: usize,
    /// How many steps the pictures have taken; each page reads its own step
    /// from it.
    at: usize,
    _loop: Task<()>,
    _watch: Subscription,
}

impl Body {
    pub(super) fn new(workspace: Entity<Workspace>, cx: &mut Context<Self>) -> Self {
        let _watch = cx.observe(&workspace, |_, _, cx| cx.notify());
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
            workspace,
            page: 0,
            at: 0,
            _loop,
            _watch,
        }
    }
}

impl Render for Body {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = Theme::of(cx).clone();
        let picture = match self.page {
            0 => whiteboard(self.at % (PLACED.len() + 1), &theme),
            _ => exports(self.at % PACKAGES.len(), &theme),
        };
        let canvases = self.workspace.read(cx).settings.features.canvases;
        let make = (self.page == 0 && canvases).then(|| {
            div().flex().justify_center().child(
                theme
                    .button("New canvas", ButtonStyle::Ghost, None)
                    .id("whats-new-canvas")
                    .on_click(|_, window, cx| window.dispatch_action(Box::new(NewCanvas), cx)),
            )
        });
        div()
            .py_2()
            .flex()
            .flex_col()
            .gap(px(14.))
            .child(picture)
            .children(make)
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

/// A whiteboard in miniature at `step`: a note, an arrow, a shape and a frame
/// around them, each shown once its tool has been used, over the dock with
/// that tool lit. Every piece holds its place while it is hidden.
fn whiteboard(step: usize, theme: &Theme) -> Div {
    let lit = PLACED.get(step).copied().unwrap_or(CanvasTool::Select);
    let shown = |tool: CanvasTool| PLACED.iter().position(|placed| *placed == tool) <= Some(step);
    let reveal = |piece: Div, tool: CanvasTool| piece.opacity(if shown(tool) { 1. } else { 0. });
    let yellow = canvas::paint::color(theme, NOTE_COLOR).unwrap_or(theme.warning);
    let note = div()
        .size(px(52.))
        .p(px(6.))
        .flex()
        .flex_col()
        .gap(px(4.))
        .rounded(px(4.))
        .border_1()
        .border_color(yellow)
        .bg(yellow.opacity(0.22))
        .child(line(0.8, yellow))
        .child(line(0.5, yellow));
    let arrow = div()
        .flex()
        .flex_row()
        .items_center()
        .child(div().w(px(44.)).h(px(1.5)).bg(theme.text_muted))
        .child(
            icons::icon(icons::glyph::ChevronRight)
                .size(px(12.))
                .ml(px(-5.))
                .text_color(theme.text_muted),
        );
    let shape = div()
        .w(px(72.))
        .h(px(44.))
        .flex()
        .items_center()
        .justify_center()
        .rounded_full()
        .border_1()
        .border_color(theme.border)
        .bg(theme.surface_card)
        .child(div().w(px(32.)).child(line(1., theme.element_hover)));
    let frame = div()
        .relative()
        .px(px(18.))
        .pt(px(22.))
        .pb(px(16.))
        .flex()
        .flex_row()
        .items_center()
        .gap(px(10.))
        .rounded(px(6.))
        .border_1()
        .border_color(match shown(CanvasTool::Frame) {
            true => theme.border,
            false => Hsla::transparent_black(),
        })
        .child(reveal(
            div()
                .absolute()
                .top(px(4.))
                .left(px(8.))
                .text_style(TextStyle::Caption)
                .text_color(theme.text_muted)
                .child("Frame"),
            CanvasTool::Frame,
        ))
        .child(reveal(note, CanvasTool::Note))
        .child(reveal(arrow, CanvasTool::Arrow))
        .child(reveal(shape, CanvasTool::Shape));
    let dock = div()
        .absolute()
        .left_0()
        .right_0()
        .bottom(px(10.))
        .flex()
        .justify_center()
        .child(
            div()
                .flex()
                .flex_row()
                .gap(px(2.))
                .p(px(3.))
                .rounded_full()
                .border_1()
                .border_color(theme.border)
                .bg(theme.surface_card)
                .children(TOOLS.map(|(tool, _, _, _, glyph)| {
                    div()
                        .p(px(4.))
                        .rounded_full()
                        .when(tool == lit, |mark| mark.bg(theme.element_active))
                        .child(
                            icons::icon(glyph)
                                .size(px(12.))
                                .text_color(match tool == lit {
                                    true => theme.text,
                                    false => theme.text_muted,
                                }),
                        )
                })),
        );
    picture(theme)
        .flex()
        .justify_center()
        .pt(px(18.))
        .child(frame)
        .child(dock)
}

/// The exports in miniature at `step`: an artboard beside what a design is
/// written out as, `step`'s lit, and a table beside its workbook.
fn exports(step: usize, theme: &Theme) -> Div {
    let page = div()
        .w(px(84.))
        .h(px(56.))
        .flex()
        .flex_col()
        .gap(px(5.))
        .p(px(6.))
        .border_1()
        .border_color(theme.border)
        .bg(theme.surface_card)
        .child(
            div()
                .h(px(8.))
                .w_full()
                .rounded(px(2.))
                .bg(theme.element_active),
        )
        .child(line(0.9, theme.element_hover))
        .child(line(0.6, theme.element_hover));
    let table = div()
        .w(px(84.))
        .flex()
        .flex_col()
        .border_1()
        .border_color(theme.border)
        .bg(theme.surface_card)
        .children((0..3).map(|row| {
            div()
                .flex()
                .flex_row()
                .when(row > 0, |cells| {
                    cells.border_t_1().border_color(theme.border)
                })
                .children((0..3).map(|column| {
                    div()
                        .flex_1()
                        .h(px(12.))
                        .when(column > 0, |cell| {
                            cell.border_l_1().border_color(theme.border)
                        })
                        .when(row == 0, |cell| cell.bg(theme.element_hover))
                }))
        }));
    let packages = div().flex().flex_row().gap(px(6.)).children(
        PACKAGES
            .iter()
            .enumerate()
            .map(|(at, (label, glyph))| chip(label, glyph, at == step, theme)),
    );
    let row = |from: Div, to: Div| {
        div()
            .flex()
            .flex_row()
            .items_center()
            .gap(px(12.))
            .child(from)
            .child(
                icons::icon(icons::glyph::ArrowRight)
                    .size(px(14.))
                    .text_color(theme.text_muted),
            )
            .child(to)
    };
    picture(theme)
        .flex()
        .flex_col()
        .justify_center()
        .px(px(20.))
        .gap(px(16.))
        .child(row(page, packages))
        .child(row(table, chip("XLSX", icons::glyph::Sheet, true, theme)))
}

/// One file an export writes: its mark and its name, lit while it is the one
/// written.
fn chip(label: &'static str, glyph: &'static [u8], lit: bool, theme: &Theme) -> Div {
    div()
        .flex()
        .flex_row()
        .items_center()
        .gap(px(4.))
        .px(px(6.))
        .py(px(3.))
        .rounded(px(6.))
        .border_1()
        .border_color(match lit {
            true => theme.accent,
            false => theme.border,
        })
        .text_style(TextStyle::Caption)
        .text_color(match lit {
            true => theme.text,
            false => theme.text_muted,
        })
        .child(icons::icon(glyph).size(px(12.)))
        .child(label)
}

/// A line of text standing in for words, `share` of its row wide.
fn line(share: f32, color: Hsla) -> Div {
    div().h(px(4.)).w(relative(share)).rounded_full().bg(color)
}

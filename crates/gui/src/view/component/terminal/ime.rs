//! Text from the platform: typed characters, dead keys and input methods.

use crate::{model::typography, view::component::terminal::Terminal};
use bezel::{
    gpui::{
        App, Bounds, Entity, InputHandler, Pixels, Point, SharedString, TextAlign, TextRun,
        UTF16Selection, UnderlineStyle, Window, fill, font, point, px, size,
    },
    theme::Theme,
};
use std::ops::Range;

/// The focused terminal, as the platform's text input writes to it.
pub struct TerminalInput(pub Entity<Terminal>);

impl InputHandler for TerminalInput {
    fn selected_text_range(
        &mut self,
        _: bool,
        _: &mut Window,
        _: &mut App,
    ) -> Option<UTF16Selection> {
        // macOS starts no composition in a client without a selection.
        Some(UTF16Selection {
            range: 0..0,
            reversed: false,
        })
    }

    fn marked_text_range(&mut self, _: &mut Window, cx: &mut App) -> Option<Range<usize>> {
        let marked = self.0.read(cx).marked.as_ref()?;
        Some(0..marked.encode_utf16().count())
    }

    fn text_for_range(
        &mut self,
        _: Range<usize>,
        _: &mut Option<Range<usize>>,
        _: &mut Window,
        _: &mut App,
    ) -> Option<String> {
        None
    }

    fn replace_text_in_range(
        &mut self,
        _: Option<Range<usize>>,
        text: &str,
        window: &mut Window,
        cx: &mut App,
    ) {
        self.0.update(cx, |terminal, cx| {
            terminal.marked = None;
            // A chord the terminal left alone can come back as its control
            // character: `ctrl-shift-c` as `ctrl-c`'s.
            if text.chars().any(|c| !c.is_control()) {
                terminal.typed(text.as_bytes().to_vec(), cx);
            }
            cx.notify();
        });
        window.invalidate_character_coordinates();
    }

    fn replace_and_mark_text_in_range(
        &mut self,
        _: Option<Range<usize>>,
        text: &str,
        _: Option<Range<usize>>,
        window: &mut Window,
        cx: &mut App,
    ) {
        self.0.update(cx, |terminal, cx| {
            terminal.marked = (!text.is_empty()).then(|| text.to_owned());
            // The key that began this never reached the program.
            terminal.pressed_keys.clear();
            terminal.buffer.update(cx, |buffer, cx| {
                buffer.emulator.scroll_to_bottom();
                cx.notify();
            });
            cx.notify();
        });
        window.invalidate_character_coordinates();
    }

    fn unmark_text(&mut self, _: &mut Window, cx: &mut App) {
        self.0.update(cx, |terminal, cx| {
            terminal.marked = None;
            cx.notify();
        });
    }

    fn bounds_for_range(
        &mut self,
        _: Range<usize>,
        _: &mut Window,
        cx: &mut App,
    ) -> Option<Bounds<Pixels>> {
        self.0.read(cx).cursor_bounds()
    }

    fn character_index_for_point(
        &mut self,
        _: Point<Pixels>,
        _: &mut Window,
        _: &mut App,
    ) -> Option<usize> {
        None
    }

    fn apple_press_and_hold_enabled(&mut self) -> bool {
        false
    }

    fn prefers_ime_for_printable_keys(&mut self, window: &mut Window, cx: &mut App) -> bool {
        // In this mode the terminal encodes every key it is given, so an input
        // method has to see them first. Option stays Meta.
        !window.modifiers().alt
            && self
                .0
                .read(cx)
                .buffer
                .read(cx)
                .emulator
                .keyboard_mode()
                .all_as_escapes
    }
}

impl Terminal {
    /// The cursor's cell in window coordinates. For a program that hides its
    /// cursor, the cell it was last shown in.
    fn cursor_bounds(&self) -> Option<Bounds<Pixels>> {
        let grid = self.geometry?;
        let (row, col) = self.cursor_cell;
        let row = row.min((grid.rows as usize).saturating_sub(1));
        let col = col.min((grid.cols as usize).saturating_sub(1));
        Some(Bounds::new(
            grid.origin + point(px(col as f32 * grid.cell_w), px(row as f32 * grid.line_h)),
            size(px(grid.cell_w), px(grid.line_h)),
        ))
    }

    /// Draw the text being composed over the grid at the cursor, moved left
    /// where it would run past the last column.
    pub(super) fn paint_marked(&self, window: &mut Window, cx: &mut App) {
        let (Some(marked), Some(cursor), Some(grid)) =
            (&self.marked, self.cursor_bounds(), self.geometry)
        else {
            return;
        };
        let theme = Theme::of(cx);
        let background = theme.terminal_bg;
        let run = TextRun {
            len: marked.len(),
            font: font(theme.font_mono.clone()),
            color: theme.text,
            background_color: None,
            underline: Some(UnderlineStyle {
                thickness: px(1.),
                color: Some(theme.text),
                wavy: false,
            }),
            strikethrough: None,
        };
        let line = window.text_system().shape_line(
            SharedString::from(marked.clone()),
            px(typography::terminal_size(cx)),
            &[run],
            None,
        );
        let right = grid.origin.x + px(grid.cols as f32 * grid.cell_w);
        let origin = point(
            cursor.origin.x.min(right - line.width).max(grid.origin.x),
            cursor.origin.y,
        );
        let height = cursor.size.height;
        window.paint_quad(fill(
            Bounds::new(origin, size(line.width.max(cursor.size.width), height)),
            background,
        ));
        let _ = line.paint(origin, height, TextAlign::Left, None, window, cx);
    }
}

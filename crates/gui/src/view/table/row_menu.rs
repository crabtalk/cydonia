//! A row's menu, opened on its number or anywhere on the row, and what the
//! menu does.

use crate::view::{
    kit::menu::{self, MenuHost as _},
    table::{TableMenu, TableView, grid},
};
use artifact::table::{Range, rows::Edit};
use bezel::{
    gpui::{Context, MouseButton, Window},
    ui::{context_menu::Place, icons, menu::Item},
};
use protocol::table::Write;

/// Where a new row goes beside the row it was asked from.
#[derive(Clone, Copy)]
enum Side {
    Above,
    Below,
}

impl TableView {
    /// Open the menu of the row `rowid` at `place`, or shut it where it is the
    /// one up. Where whole rows are selected and take `rowid` in, it deletes
    /// them all.
    pub(super) fn open_row_menu(
        &mut self,
        rowid: i64,
        manual: bool,
        place: Place,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.commit_cell(cx);
        let rowids = self.selected_rows(rowid, cx).unwrap_or_else(|| vec![rowid]);
        self.toggle_menu(
            TableMenu::Row(rowid),
            place,
            move |_, _, _| {
                let mut rows = Vec::new();
                if manual {
                    for (label, glyph, side) in [
                        ("Insert row above", icons::arrows::ArrowUp, Side::Above),
                        ("Insert row below", icons::arrows::ArrowDown, Side::Below),
                    ] {
                        rows.push(menu::row::<Self>(
                            Item::action(label).with_icon(glyph),
                            move |this, _, cx| this.insert_row(rowid, side, cx),
                        ));
                    }
                }
                rows.push(menu::row::<Self>(
                    Item::action("Duplicate").with_icon(icons::text::Copy),
                    move |this, _, cx| this.duplicate_row(rowid, cx),
                ));
                // Positions are the sheet's own order, which a sort hides.
                if manual {
                    rows.push(menu::row::<Self>(
                        Item::action("Copy link").with_icon(icons::text::Link),
                        move |this, _, cx| this.copy_row_link(rowid, cx),
                    ));
                }
                let label = match rowids.len() {
                    1 => "Delete row".to_owned(),
                    count => format!("Delete {count} rows"),
                };
                let rowids = rowids.clone();
                rows.push(menu::row::<Self>(
                    Item::action(label).with_icon(icons::files::Trash),
                    move |this, _, cx| this.delete_rows(rowids.clone(), cx),
                ));
                rows
            },
            window,
            cx,
        );
    }

    /// Put the link to the selection on the clipboard where it takes in the
    /// row `rowid`, else to the row.
    fn copy_row_link(&self, rowid: i64, cx: &mut Context<Self>) {
        let Some(sheet) = self.shown_sheet(cx) else {
            return;
        };
        let Some(page) = self.page(cx) else {
            return;
        };
        let Some(row) = page.rows.iter().position(|held| held.rowid == rowid) else {
            return;
        };
        let row = row as u32;
        let order = self
            .source
            .read(cx)
            .record
            .column_layout
            .order(&page.columns);
        let selected = self
            .grid
            .range
            .as_ref()
            .filter(|range| range.current(page.revision, self.source.read(cx).sort.as_ref()))
            .and_then(|range| Some((range.span, range.limits(&page.columns, &order)?)))
            .filter(|(_, (rows, _))| rows.contains(&i64::from(row)));
        let range = match selected {
            Some((span, (rows, columns))) => Range {
                columns: (span != grid::Span::Rows)
                    .then(|| (*columns.start() as u32, *columns.end() as u32)),
                rows: (span != grid::Span::Columns)
                    .then(|| (*rows.start() as u32, *rows.end() as u32)),
            },
            None => Range {
                columns: None,
                rows: Some((row, row)),
            },
        };
        self.copy_link(sheet, Some(range), cx);
    }

    /// The right press on a row: its menu, at the pointer.
    pub(super) fn row_pressed(
        &mut self,
        rowid: i64,
        manual: bool,
        event: &bezel::gpui::MouseDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if event.button == MouseButton::Right {
            self.open_row_menu(rowid, manual, Place::At(event.position), window, cx);
        }
    }

    /// Add an empty row beside the row `rowid`.
    fn insert_row(&mut self, rowid: i64, side: Side, cx: &mut Context<Self>) {
        let added = self.written(Write::AddRows(1), cx);
        cx.spawn(async move |this, cx| {
            let Ok(answer) = added.await else {
                return;
            };
            let Some(row) = answer.rows.first().copied() else {
                return;
            };
            let (after, before) = match side {
                Side::Above => (None, Some(rowid)),
                Side::Below => (Some(rowid), None),
            };
            let _ = this.update(cx, |this, cx| {
                this.write(
                    Write::MoveRow {
                        row,
                        after,
                        before,
                        revision: answer.to,
                    },
                    cx,
                );
            });
        })
        .detach();
    }

    /// Add a copy of the row `rowid` after it.
    fn duplicate_row(&mut self, rowid: i64, cx: &mut Context<Self>) {
        let Some((columns, cells, manual)) = self.page(cx).and_then(|page| {
            let row = page.rows.iter().find(|row| row.rowid == rowid)?;
            Some((
                page.columns.clone(),
                row.cells.clone(),
                self.source.read(cx).sort.is_none(),
            ))
        }) else {
            return;
        };
        let added = self.written(Write::AddRows(1), cx);
        cx.spawn(async move |this, cx| {
            let Ok(answer) = added.await else {
                return;
            };
            let Some(row) = answer.rows.first().copied() else {
                return;
            };
            let _ = this.update(cx, |this, cx| {
                let edits = columns
                    .iter()
                    .zip(cells)
                    .filter(|(_, value)| !value.is_null())
                    .map(|(column, value)| Edit {
                        rowid: row,
                        column: column.name.clone(),
                        value,
                    })
                    .collect();
                this.write(
                    Write::Cells {
                        edits,
                        revision: Some(answer.to),
                    },
                    cx,
                );
                if manual {
                    this.write(
                        Write::MoveRow {
                            row,
                            after: Some(rowid),
                            before: None,
                            revision: answer.to,
                        },
                        cx,
                    );
                }
            });
        })
        .detach();
    }
}

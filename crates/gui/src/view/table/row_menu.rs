//! A row's `···` at its trailing edge, which moves the row and opens its
//! menu, and what the menu does.

use crate::view::{
    kit::menu::{self, MenuHost as _},
    table::{LINE, RowDrag, TableMenu, TableView},
};
use artifact::table::rows::{Edit, Revision};
use bezel::{
    gpui::{AnyElement, Context, MouseButton, Window, prelude::*, px},
    theme::Theme,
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
    /// The `···` of the row `rowid`, read at `revision`, shown while the row is
    /// hovered or its menu is open. Dragging it moves the row where the order
    /// is the table's own (`manual`); a press opens the row's menu.
    pub(super) fn row_handle(
        &self,
        rowid: i64,
        revision: Revision,
        manual: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let key = TableMenu::Row(rowid);
        let open = self.menu.key() == Some(&key);
        let handle = menu::button(
            format!("row-handle-{rowid}"),
            icons::layout::Ellipsis,
            menu::Reveal::Group("grid-row"),
            open,
            cx,
        )
        .debug_selector(move || format!("table-row-handle-{rowid}"))
        // Square at a button's height, taller than the line a row keeps: it
        // stands over the cell's padding rather than growing the row.
        .my(px((LINE - Theme::BUTTON_HEIGHT) / 2.))
        .on_click(cx.listener(move |this, _, window, cx| {
            cx.stop_propagation();
            this.open_row_menu(rowid, manual, Place::Below, window, cx);
        }))
        .children(self.menu_here(&key, format!("row-menu-{rowid}"), window, cx));
        let handle = self.menu_trigger(handle, key, cx);
        match manual {
            true => self
                .row_drag
                .handle(
                    RowDrag {
                        id: rowid,
                        revision,
                    },
                    handle,
                )
                .into_any_element(),
            false => handle.into_any_element(),
        }
    }

    /// Open the menu of the row `rowid` at `place`, or shut it where it is the
    /// one up.
    pub(super) fn open_row_menu(
        &mut self,
        rowid: i64,
        manual: bool,
        place: Place,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.commit_cell(cx);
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
                rows.push(menu::row::<Self>(
                    Item::action("Delete row").with_icon(icons::files::Trash),
                    move |this, _, cx| this.delete_row(rowid, cx),
                ));
                rows
            },
            window,
            cx,
        );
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

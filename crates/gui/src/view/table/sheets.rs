//! The bar under a table's grid: its sheets in order, the one shown raised,
//! and the `+` that adds one. A press shows a sheet, a double press renames
//! it, a right press opens its menu, and a drag moves it.

use crate::{
    model::workspace::Showing,
    view::{
        kit::{
            layout,
            menu::{self, MenuHost as _},
        },
        table::{Cell, TableMenu, TableView},
    },
};
use artifact::{reference::Within, table::Range};
use bezel::{
    gpui::{
        AnyElement, App, ClickEvent, ClipboardItem, Context, MouseButton, SharedString, Window,
        div, prelude::*, px,
    },
    theme::{TextStyle, Theme, Typeset as _},
    ui::{
        context_menu::Place,
        icons,
        menu::Item,
        tabs,
        tooltip::{Tooltip, TooltipExt as _},
        widgets::Buttons as _,
    },
};
use protocol::table::Write;

/// The bar's height.
const BAR: f32 = 40.;
/// The width a sheet's name field takes in its tab.
const NAMING: f32 = 120.;

/// What the bar keeps between frames: the drag that moves a sheet.
pub(super) struct Sheets {
    reorder: tabs::Reorder<u32>,
}

impl Default for Sheets {
    fn default() -> Self {
        Self {
            reorder: tabs::Reorder::new(),
        }
    }
}

impl TableView {
    /// The bar: the `+`, then a tab for each sheet.
    pub(super) fn sheet_bar(&mut self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let theme = Theme::of(cx).clone();
        let floating = self.workspace.read(cx).settings.appearance.floating;
        let sheets = self.book.read(cx).record.sheets.clone();
        let front = self.shown_sheet(cx);
        let mut strip: tabs::Strip<u32> = sheets.iter().map(|sheet| sheet.id).collect();
        if let Some(front) = front {
            strip.activate(&front);
        }
        let many = sheets.len() > 1;
        let tabs: Vec<_> = sheets
            .iter()
            .map(|sheet| {
                let id = sheet.id;
                let key = SharedString::from(format!("sheet-{id}"));
                let state = match front == Some(id) {
                    true => tabs::State::Front,
                    false => tabs::State::Resting,
                };
                let naming = self.cell == Some(Cell::Sheet(id));
                let label = match naming {
                    true => tabs::Label::new(""),
                    false => tabs::Label::new(sheet.name.clone()),
                };
                let tab = tabs::tab(&theme, key, label, state)
                    .debug_selector(move || format!("table-sheet-{id}"))
                    .when(naming, |tab| {
                        tab.child(div().w(px(NAMING)).child(self.cell_editor(cx)))
                    })
                    .on_click(cx.listener(move |this, event: &ClickEvent, window, cx| {
                        if event.click_count() > 1 {
                            this.edit_cell(Cell::Sheet(id), window, cx);
                        } else {
                            this.show_sheet(id, cx);
                        }
                    }))
                    .on_mouse_down(
                        MouseButton::Right,
                        cx.listener(
                            move |this, event: &bezel::gpui::MouseDownEvent, window, cx| {
                                cx.stop_propagation();
                                this.open_sheet_menu(
                                    id,
                                    many,
                                    Place::At(event.position),
                                    window,
                                    cx,
                                );
                            },
                        ),
                    )
                    .children(self.menu_here(
                        &TableMenu::Sheet(id),
                        format!("sheet-menu-{id}"),
                        window,
                        cx,
                    ));
                (id, tab)
            })
            .collect();
        let order: Vec<u32> = strip.tabs().to_vec();
        let bar = self
            .sheets
            .reorder
            .bar("table-sheets", &strip, tabs)
            .on_track(layout::tab_track(floating))
            .on_reorder(cx.listener(move |this, moved: &tabs::Move, _, cx| {
                let mut order = order.clone();
                let sheet = order.remove(moved.from);
                order.insert(moved.to, sheet);
                let write = Write::MoveSheet {
                    sheet,
                    after: moved.to.checked_sub(1).map(|before| order[before]),
                    before: order.get(moved.to + 1).copied(),
                };
                drop(this.write_book(write, cx));
            }));
        div()
            .flex_none()
            .h(px(BAR))
            .flex()
            .items_center()
            .gap(px(8.))
            .px(px(8.))
            .border_t_1()
            .border_color(theme.border)
            .text_style(TextStyle::Body)
            .text_color(theme.text_muted)
            .child(
                theme
                    .ghost("table-add-sheet")
                    .debug_selector(|| "table-add-sheet".into())
                    .flex_none()
                    .child(
                        icons::icon(icons::math::Plus)
                            .size(px(14.))
                            .text_color(theme.text_muted),
                    )
                    .with_tooltip(|window, cx| Tooltip::text("New sheet", window, cx))
                    .on_click(
                        cx.listener(|this, _, _, cx| this.add_sheet(Write::AddSheet(None), cx)),
                    ),
            )
            .child(bar)
            .into_any_element()
    }

    /// Open the menu of the sheet `sheet` at `place`, or shut it where it is
    /// the one up. Delete is offered while the table has another sheet.
    fn open_sheet_menu(
        &mut self,
        sheet: u32,
        many: bool,
        place: Place,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.commit_cell(cx);
        self.toggle_menu(
            TableMenu::Sheet(sheet),
            place,
            move |_, _, _| {
                let mut rows = vec![
                    menu::row::<Self>(
                        Item::action("Rename").with_icon(icons::text::SquarePen),
                        move |this, window, cx| this.edit_cell(Cell::Sheet(sheet), window, cx),
                    ),
                    menu::row::<Self>(
                        Item::action("Duplicate").with_icon(icons::text::Copy),
                        move |this, _, cx| this.add_sheet(Write::DuplicateSheet(sheet), cx),
                    ),
                    menu::row::<Self>(
                        Item::action("Copy link").with_icon(icons::text::Link),
                        move |this, _, cx| this.copy_link(sheet, None, cx),
                    ),
                ];
                if many {
                    rows.push(menu::row::<Self>(
                        Item::action("Delete sheet").with_icon(icons::files::Trash),
                        move |this, _, cx| {
                            this.commit_cell(cx);
                            drop(this.write_book(Write::DeleteSheet(sheet), cx));
                        },
                    ));
                }
                rows
            },
            window,
            cx,
        );
    }

    /// Put the link to the sheet `sheet`, or to `range` of its cells, on the
    /// clipboard.
    pub(super) fn copy_link(&self, sheet: u32, range: Option<Range>, cx: &mut Context<Self>) {
        let entry = &self.table;
        let link = self.workspace.read(cx).link_within(
            entry.project,
            &Showing::Table(entry.id.clone()),
            Some(Within::Sheet {
                id: Some(u64::from(sheet)),
                range,
            }),
            cx,
        );
        if let Some(link) = link {
            cx.write_to_clipboard(ClipboardItem::new_string(link));
        }
    }

    /// The id of the sheet shown.
    pub(super) fn shown_sheet(&self, cx: &App) -> Option<u32> {
        let shown = &self.source.read(cx).record.key;
        self.book
            .read(cx)
            .record
            .sheets
            .iter()
            .find(|sheet| sheet.key == *shown)
            .map(|sheet| sheet.id)
    }

    /// Make `write`, which adds a sheet, and show the sheet it added.
    fn add_sheet(&mut self, write: Write, cx: &mut Context<Self>) {
        self.commit_cell(cx);
        let added = self.write_book(write, cx);
        cx.spawn(async move |this, cx| {
            let Some(sheet) = added.await.ok().and_then(|answer| answer.sheet) else {
                return;
            };
            let _ = this.update(cx, |this, cx| this.show_sheet(sheet, cx));
        })
        .detach();
    }
}

//! The table pane: one table's rows, and the sidebar row that opens it.
//!
use crate::{
    model::{
        host::Answered as _,
        table::Table,
        workspace::{Entry, Member, Opening, Workspace},
    },
    view::{
        kit::{
            link,
            menu::{self, MenuHost},
            text,
        },
        sidebar::Row,
        window::{
            reach::InWindow,
            root::{Cydonia, NewTable},
        },
    },
};
use artifact::table::{
    ColType, Column, ColumnDisplay, ColumnFormat, ColumnLayout, DateFormat, MAX_DECIMAL_PLACES,
    Range,
    rows::{Page, Revision, Row as TableRow},
};
use bezel::{
    gpui::{
        self, AnyElement, App, Axis, ClickEvent, Context, Div, DragMoveEvent, Empty, Entity,
        EntityId, Focusable as _, Font, FontWeight, KeyBinding, ListAlignment, ListOffset,
        ListSizingBehavior, ListState, MouseButton, Pixels, ScrollHandle, SharedString, Stateful,
        Subscription, TextRun, WeakEntity, Window, actions, div, font, prelude::*, px,
    },
    theme::{Selection, TextStyle, Theme, Typeset},
    ui::{
        context_menu::{ContextMenu, Place},
        drag, focus, icons,
        input::{Shape, TextField},
        menu::Item,
        popover::Popup,
        scroll as scrollbars, table,
        tooltip::{Tooltip, TooltipExt as _},
        widgets::{Buttons, Layout as _, SplitStyle},
    },
};
use markdown::{Link, Links as _};
use protocol::table::{Answer, Sort, Write};
use serde_json::Value;
use std::{
    cell::RefCell,
    collections::{BTreeSet, HashMap},
    ops::RangeInclusive,
    rc::Rc,
};

mod article;
mod cells;
mod clipboard;
mod grid;
mod row_menu;
mod sheets;

/// Claimed on top of `TextField`, so `enter` files the cell here and stays a
/// newline in every other field.
const KEY_CONTEXT: &str = "CydoniaCell";

/// The line box every cell keeps, focused or not. It is what `TextField`
/// renders at and cannot be told otherwise, so a cell that sized itself to its
/// own text would grow the row the moment you clicked into it.
pub(super) const LINE: f32 = 18.;

/// An empty column's width, past the table's own.
const BLANK_WIDTH: f32 = 120.;
/// The fewest columns a sheet shows, its own and empty ones: A to Z.
const SHEET_COLUMNS: usize = 26;
/// The band of letters over the columns.
const BAND: f32 = 22.;
/// The row numbers' gutter: its least width, and what each digit adds.
const GUTTER: f32 = 40.;
const GUTTER_DIGIT: f32 = 8.;

/// A column's width before it is fitted: one whose rows are still being read.
const COLUMN_WIDTH: f32 = 180.;
const MIN_COLUMN_WIDTH: f32 = 80.;
/// The widest a column is fitted to; a longer value wraps or truncates.
const MAX_FIT_WIDTH: f32 = 320.;
/// Room a heading keeps beside its label for the sort arrow.
const SORT_MARK: f32 = 15.;
/// The type mark before a header's name, and the gap after it.
const TYPE_MARK: f32 = 16.;
/// Room a value keeps beside it for a select's chevron or a link's button.
const VALUE_MARK: f32 = 20.;
const COLUMN_RESIZE_HIT: f32 = 12.;
/// How far past the viewport the list builds rows, so a short scroll or a
/// keyboard move lands on rows already laid out.
const LIST_OVERDRAW: f32 = 500.;
const INSET: f32 = 24.;
const PREVIEW_INSET: f32 = 16.;

/// The columns' widths fitted to their content, by name. Kept for as long
/// as the view is: another page, a sort or an edit does not refit a column.
#[derive(Default)]
struct Sizing {
    fitted: HashMap<String, Pixels>,
}

impl Sizing {
    fn columns(
        &self,
        columns: &[Column],
        order: &[usize],
        layout: &ColumnLayout,
        resizing: Option<&Resizing>,
        tail: Pixels,
    ) -> (Vec<table::Column>, Pixels) {
        let mut width = tail + px(2.);
        let declared = order
            .iter()
            .map(|&ix| {
                let column = &columns[ix];
                let measure = resizing
                    .filter(|resize| resize.column == column.name)
                    .map(|resize| resize.current)
                    .or_else(|| {
                        layout
                            .settings
                            .get(&column.name)?
                            .width
                            .map(|width| px(width as f32).max(px(MIN_COLUMN_WIDTH)))
                    })
                    .or_else(|| self.fitted.get(&column.name).copied())
                    .unwrap_or(px(COLUMN_WIDTH));
                width += measure;
                let declared =
                    table::Column::new(column.name.clone(), table::Width::Fixed(measure))
                        .with_icon(glyph(column.kind));
                match column.kind {
                    ColType::Number => declared.align_end(),
                    _ => declared,
                }
            })
            .collect();
        (declared, width)
    }

    /// Fit every column not fitted yet: a check column to its header, any
    /// other to the wider of its header and its longest value in `rows`, once
    /// there are rows to read.
    fn fit(
        &mut self,
        columns: &[Column],
        rows: Option<&[TableRow]>,
        layout: &ColumnLayout,
        window: &Window,
        cx: &App,
    ) {
        let theme = Theme::of(cx);
        let shaped = |text: String, style: TextStyle, weight: FontWeight| {
            let len = text.len();
            let run = TextRun {
                len,
                font: Font {
                    weight,
                    ..font(theme.font_sans.clone())
                },
                color: theme.text,
                background_color: None,
                underline: None,
                strikethrough: None,
            };
            window
                .text_system()
                .shape_line(text.into(), px(style.painted()), &[run], None)
                .width
        };
        for (ix, column) in columns.iter().enumerate() {
            if self.fitted.contains_key(&column.name) {
                continue;
            }
            let header = shaped(
                column.name.clone(),
                TextStyle::Subheadline,
                FontWeight::MEDIUM,
            ) + px(SORT_MARK + TYPE_MARK);
            let content = match (column.kind, rows) {
                (ColType::Check, _) => px(0.),
                (_, None) => continue,
                (kind, Some(rows)) => {
                    let display = layout.settings.get(&column.name);
                    let longest = rows
                        .iter()
                        .filter_map(|row| row.cells.get(ix))
                        .map(|value| display_text(value, kind, display))
                        .max_by_key(|text| text.chars().count())
                        .unwrap_or_default();
                    let mark = match kind {
                        ColType::Select | ColType::Url => px(VALUE_MARK),
                        _ => px(0.),
                    };
                    shaped(longest, TextStyle::Body, FontWeight::NORMAL) + mark
                }
            };
            let width = (header.max(content) + px(2. * table::CELL_X))
                .clamp(px(MIN_COLUMN_WIDTH), px(MAX_FIT_WIDTH));
            self.fitted.insert(column.name.clone(), width);
        }
    }
}

/// What a render reads for the rows, shared with the rows the list builds as
/// they come into view.
struct Frame {
    columns: Vec<Column>,
    order: Vec<usize>,
    declared: Vec<table::Column>,
    /// `None` while the first page is read.
    revision: Option<Revision>,
    /// The cell the grid selection is on.
    active: Option<grid::Address>,
    /// The selection's rows and display columns.
    limits: Option<(RangeInclusive<i64>, RangeInclusive<usize>)>,
    /// Whether the selection is whole rows or columns.
    span: grid::Span,
    /// The cell a move asked to be scrolled into view.
    reveal: Option<grid::Address>,
    /// Whether rows can be dragged: the table is in its own order.
    manual: bool,
    /// The rows held, and whether they are every row of the table.
    held: usize,
    complete: bool,
    /// The cells of the rows being added, after the rows held, in
    /// `columns` order.
    adding: Vec<Vec<Value>>,
    /// The row numbers' width, and the width of every column, empty ones
    /// included.
    gutter: Pixels,
    width: Pixels,
}

impl Frame {
    /// The selection's marks over the sheet's row at `row`. Cells clip what
    /// they hold to their padding, so the marks are the line's.
    fn selection_marks(&self, row: i64, theme: &Theme) -> Vec<AnyElement> {
        let Some((rows, columns)) = self.limits.as_ref().filter(|(rows, _)| rows.contains(&row))
        else {
            return Vec::new();
        };
        let edges: Vec<Pixels> = std::iter::once(px(0.))
            .chain(self.declared.iter().scan(px(0.), |edge, column| {
                let table::Width::Fixed(width) = column.width else {
                    unreachable!("table columns have measured widths");
                };
                *edge += width;
                Some(*edge)
            }))
            .collect();
        let over = |first: usize, last: usize| {
            div()
                .absolute()
                .top_0()
                .bottom_0()
                .left(edges[first])
                .w(edges[last + 1] - edges[first])
        };
        let wash = theme.accent.opacity(0.12);
        let band = |mark: Div| {
            mark.bg(wash)
                .border_color(theme.accent)
                .border_l_1()
                .border_r_1()
                .when(row == *rows.start(), |mark| mark.border_t_1())
                .when(row == *rows.end(), |mark| mark.border_b_1())
                .into_any_element()
        };
        let (first, last) = (*columns.start(), *columns.end());
        match self.span {
            grid::Span::Rows => vec![band(div().absolute().inset_0())],
            grid::Span::Columns => vec![band(over(first, last))],
            grid::Span::Cells => {
                let active = self
                    .active
                    .as_ref()
                    .filter(|active| active.row == row)
                    .and_then(|active| {
                        self.order
                            .iter()
                            .position(|&ix| self.columns[ix].name == active.column)
                    })
                    .filter(|ix| columns.contains(ix));
                let Some(active) = active else {
                    return vec![over(first, last).bg(wash).into_any_element()];
                };
                [(first, active.checked_sub(1)), (active + 1, Some(last))]
                    .into_iter()
                    .filter_map(|(from, to)| to.filter(|&to| from <= to).map(|to| (from, to)))
                    .map(|(from, to)| over(from, to).bg(wash).into_any_element())
                    .chain(std::iter::once(
                        over(active, active)
                            .border_2()
                            .border_color(theme.accent)
                            .into_any_element(),
                    ))
                    .collect()
            }
        }
    }
}

/// A cell's text as drawn, and the link it opens.
#[derive(Clone)]
struct Shown {
    contents: SharedString,
    url: Option<url::Url>,
}

/// The rows of a [`TableView`]'s page, drawn as a list of their own: a scroll
/// notifies this view and redraws the rows alone, not the header around them.
struct TableRows {
    table: WeakEntity<TableView>,
    list: ListState,
}

impl Render for TableRows {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let table = self.table.clone();
        gpui::list(self.list.clone(), move |ix, window, cx| {
            table
                .update(cx, |table, cx| table.grid_row(ix, window, cx))
                .unwrap_or_else(|_| Empty.into_any_element())
        })
        .with_sizing_behavior(ListSizingBehavior::Infer)
        .min_h_0()
    }
}

/// What a list's row heights depend on beyond its row count.
#[derive(PartialEq)]
struct Listed {
    revision: Option<Revision>,
    drawn: u64,
    sort: Option<Sort>,
    widths: Vec<Pixels>,
}

struct Resizing {
    column: String,
    start: Pixels,
    width: Pixels,
    current: Pixels,
}

struct ColumnResize(EntityId);

#[derive(Clone)]
struct RowDrag {
    id: i64,
    revision: Revision,
}

impl PartialEq for RowDrag {
    fn eq(&self, other: &Self) -> bool {
        self.id == other.id
    }
}

actions!(cydonia_table, [CommitCell, DismissCell]);

pub fn bindings() -> Vec<KeyBinding> {
    let ctx = Some(KEY_CONTEXT);
    let mut keys = vec![
        KeyBinding::new("enter", CommitCell, ctx),
        KeyBinding::new("escape", DismissCell, ctx),
    ];
    keys.extend(grid::bindings());
    keys
}

/// The pane's field for cells and column headings.
pub fn field(cx: &mut App) -> Entity<TextField> {
    cx.new(|cx| {
        TextField::new(cx)
            .with_shape(Shape::Line)
            .with_key_context(KEY_CONTEXT)
            .with_frame(false)
    })
}

/// What the field is attached to.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Cell {
    /// A value being written, in the row with this id.
    Value { rowid: i64, column: String },
    /// A column being renamed.
    Head(String),
    Option {
        column: String,
        previous: Option<String>,
    },
    /// A value typed into the first empty row, under this column; the row is
    /// made when it is filed.
    Fresh { column: String },
    /// The name typed over the first empty column; the column is made when
    /// it is filed.
    Naming,
    /// A sheet being renamed, by its id.
    Sheet(u32),
}

#[derive(Clone, PartialEq, Eq)]
pub(crate) enum TableMenu {
    Column(String),
    /// A row's, by its id.
    Row(i64),
    /// A sheet's, by its id.
    Sheet(u32),
}

impl Cydonia {
    // ── mutations ────────────────────────────────────────────────

    /// The menu's New Table. The sidebar's `+` names a project by the heading
    /// it sits under; the menu bar has only the one in front.
    pub(crate) fn new_table_action(
        &mut self,
        _: &NewTable,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(project) = self.workspace.read(cx).active else {
            return;
        };
        self.new_table(project, window, cx);
    }

    pub(crate) fn new_table(
        &mut self,
        project: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.commit(cx);
        self.select_project(project, cx);
        self.workspace
            .update(cx, |workspace, cx| workspace.new_table(cx))
            .answered_in(self, window, cx, move |this, ix, window, cx| {
                if let Some(ix) = ix
                    && let Some(member) = this.workspace.read(cx).table_member(project, ix)
                {
                    this.land_member(member, window, cx);
                }
            })
            .detach();
    }

    pub(crate) fn open_table(
        &mut self,
        project: usize,
        ix: usize,
        opening: Opening,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.commit(cx);
        let Some(member) = self.workspace.read(cx).table_member(project, ix) else {
            return;
        };
        self.enter_member(member, opening, window, cx);
        cx.notify();
    }

    /// The table view `on`'s pane draws, where it shows a table.
    pub(crate) fn table_view_of(&self, on: Option<&Member>, cx: &App) -> Option<Entity<TableView>> {
        self.leaf_of(on, cx)?.read(cx).table_shown(cx)
    }

    /// Open the table `row` names on its sheet `sheet`, with `range` of its
    /// cells selected.
    pub(crate) fn open_sheet(
        &mut self,
        row: &Row,
        sheet: u32,
        range: Option<Range>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.open_row(row, Opening::Preview, window, cx);
        if let Some(tab) = self.leaf_of(None, cx).cloned() {
            tab.update(cx, |tab, cx| tab.show_sheet(sheet, range, cx));
        }
    }

    /// Every table view the panes hold.
    pub(crate) fn table_views(&self, cx: &App) -> Vec<Entity<TableView>> {
        self.leaves
            .iter()
            .flat_map(|pane| pane.read(cx).tables.clone())
            .collect()
    }

    /// File every table view's open field. Called from [`Cydonia::commit`],
    /// so every way out of a pane goes through it.
    pub(crate) fn commit_cell(&mut self, cx: &mut Context<Self>) {
        for view in self.table_views(cx) {
            view.update(cx, |view, cx| view.commit_cell(cx));
        }
    }

    // ── chrome ───────────────────────────────────────────────────

    pub(crate) fn table_peek(
        &self,
        project: usize,
        at: usize,
        sheet: Option<u32>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let source = self
            .workspace
            .read(cx)
            .projects
            .get(project)?
            .tables
            .get(at)?
            .sheet(sheet, cx)?;
        let view = window.use_keyed_state(
            SharedString::from(format!("table-peek-{:?}", source.entity_id())),
            cx,
            move |_, cx| {
                cx.observe(&source, |_, _, cx| cx.notify()).detach();
                source.update(cx, |table, cx| table.load(cx));
                TablePreview {
                    source,
                    sizing: Sizing::default(),
                    scroll: ScrollHandle::new(),
                }
            },
        );
        Some(view.into_any_element())
    }
}

struct TablePreview {
    source: Entity<Table>,
    sizing: Sizing,
    scroll: ScrollHandle,
}

impl Render for TablePreview {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = Theme::of(cx).clone();
        let source = self.source.read(cx);
        if let Some(page) = source.window() {
            self.sizing.fit(
                &page.columns,
                Some(&page.rows),
                &source.record.column_layout,
                window,
                cx,
            );
        }
        let source = self.source.read(cx);
        let Some(page) = source.window() else {
            return div()
                .text_color(theme.danger)
                .child(source.error.clone().unwrap_or_default())
                .into_any_element();
        };
        let layout = &source.record.column_layout;
        let order = layout.order(&page.columns);
        let wraps = wrapping(layout, &page.columns);
        let (declared, width) = self
            .sizing
            .columns(&page.columns, &order, layout, None, px(0.));
        let headings = declared
            .iter()
            .map(|column| table::header_cell(&theme, column, None).cursor_default());
        let mut body = table::table(&theme)
            .w(width)
            .min_w_full()
            .child(table::header(&theme).children(headings));
        for (n, record) in page.rows.iter().enumerate() {
            let cells = order
                .iter()
                .map(|&ix| {
                    let column = &page.columns[ix];
                    let display = layout.settings.get(&column.name);
                    div()
                        .line_height(px(LINE))
                        .child(
                            record
                                .cells
                                .get(ix)
                                .map(|value| display_text(value, column.kind, display))
                                .unwrap_or_default(),
                        )
                        .into_any_element()
                })
                .collect();
            body = body.child(table::row_with_wrapping(
                &theme,
                &declared,
                n == 0,
                Selection::None,
                cells,
                &wraps,
            ));
        }
        let count = match page.total as usize == page.rows.len() {
            true => text::count(page.total as usize, "row", "rows"),
            false => format!("{} of {} rows", page.rows.len(), page.total),
        };
        div()
            .relative()
            .flex_1()
            .min_w_0()
            .min_h_0()
            .flex()
            .flex_col()
            .child(
                scrollbars::pane("table-peek", scrollbars::Axes::Both)
                    .flex_1()
                    .min_w_0()
                    .min_h_0()
                    .track_scroll(&self.scroll)
                    .px(px(PREVIEW_INSET))
                    .py(px(12.))
                    .child(body)
                    .child(
                        div()
                            .mt(px(8.))
                            .text_style(TextStyle::Subheadline)
                            .text_color(theme.text_faint)
                            .child(count),
                    ),
            )
            .child(scrollbars::Overlay::new(
                "table-peek-vertical",
                &self.scroll,
                Axis::Vertical,
            ))
            .child(scrollbars::Overlay::new(
                "table-peek-horizontal",
                &self.scroll,
                Axis::Horizontal,
            ))
            .into_any_element()
    }
}

/// One pane's view of one table: its rows, with the one field that writes
/// them and the column menus it opens.
pub(crate) struct TableView {
    /// The table, as the space names it.
    pub(crate) table: Entry,
    workspace: Entity<Workspace>,
    /// The table's record, with its sheets.
    book: Entity<Table>,
    /// The sheet shown: by its id, or the first.
    sheet: Option<u32>,
    /// The sheet shown, as the model holds it.
    source: Entity<Table>,
    watch: Subscription,
    sheets: sheets::Sheets,
    /// A range a link asked to be selected, until the rows it spans are read.
    reaching: Option<Range>,
    sizing: Sizing,
    horizontal: ScrollHandle,
    sideways: scrollbars::SidewaysState,
    /// The page's rows, built only while in view, then the New row button.
    list: ListState,
    /// The view drawing `list`, which a scroll redraws alone.
    rows: Entity<TableRows>,
    /// Each cell's text and link as drawn, by row and column, until the page
    /// or how it is shown changes.
    shown: RefCell<HashMap<(i64, String), Shown>>,
    /// What the list's measured heights were taken at.
    listed: Option<Listed>,
    /// What the rows the list builds are drawn from, as the last render read it.
    frame: Option<Rc<Frame>>,
    resizing: Option<Resizing>,
    column_drag: drag::Domain<(), String>,
    row_drag: drag::Domain<(), RowDrag>,
    grid: grid::Grid,
    clipboard: clipboard::Clipboard,
    root: WeakEntity<Cydonia>,
    /// What the field is attached to, and the field itself.
    pub(crate) cell: Option<Cell>,
    revision: Option<Revision>,
    original: Option<String>,
    pub(crate) cell_field: Entity<TextField>,
    menu: ContextMenu<Self, TableMenu>,
    /// The article picker, open under an article column's cell.
    picking: Popup<article::Picking>,
    /// Why the last value written to a cell was refused.
    refused: Option<String>,
    /// The date picker, open in a Date column's cell.
    dating: Option<cells::Picking>,
    /// The option picker, open under a Select column's cell.
    choosing: Popup<cells::Choosing>,
}

impl InWindow for TableView {
    fn root(&self) -> &WeakEntity<Cydonia> {
        &self.root
    }
}

impl MenuHost for TableView {
    type Key = TableMenu;

    fn menu(&self) -> &ContextMenu<Self, TableMenu> {
        &self.menu
    }

    fn menu_mut(&mut self) -> &mut ContextMenu<Self, TableMenu> {
        &mut self.menu
    }
}

impl TableView {
    pub(crate) fn new(
        table: Entry,
        workspace: Entity<Workspace>,
        root: WeakEntity<Cydonia>,
        source: Entity<Table>,
        cx: &mut Context<Self>,
    ) -> Self {
        // The sheets the bar lists.
        cx.observe(&source, |_, _, cx| cx.notify()).detach();
        let watch = Self::observe_sheet(&source, cx);
        source.update(cx, |table, cx| table.load(cx));
        // The workspace notifies when an entry is renamed or deleted, which an
        // article column's chips draw.
        cx.observe(&workspace, |this, _, cx| {
            let articles = this
                .source
                .read(cx)
                .record
                .columns
                .iter()
                .any(|column| column.kind == ColType::Article);
            if articles {
                cx.notify();
            }
        })
        .detach();
        let list = ListState::new(0, ListAlignment::Top, px(LIST_OVERDRAW));
        let rows = {
            let (table, list) = (cx.weak_entity(), list.clone());
            cx.new(|_| TableRows { table, list })
        };
        Self {
            table,
            workspace,
            book: source.clone(),
            sheet: None,
            source,
            watch,
            sheets: sheets::Sheets::default(),
            reaching: None,
            sizing: Sizing::default(),
            horizontal: ScrollHandle::new(),
            sideways: scrollbars::SidewaysState::default(),
            list,
            rows,
            shown: RefCell::default(),
            listed: None,
            frame: None,
            resizing: None,
            column_drag: drag::Domain::with_ghost(|name: &String, _, _| {
                drag::ghost_label("table-column-ghost", name.clone()).into_any_element()
            }),
            row_drag: drag::Domain::with_ghost(|_, _, _| {
                drag::ghost_label("table-row-ghost", "Move row").into_any_element()
            }),
            grid: grid::Grid {
                focus: cx.focus_handle(),
                range: None,
                reveal: None,
            },
            clipboard: clipboard::Clipboard::default(),
            root,
            cell: None,
            revision: None,
            original: None,
            cell_field: field(cx),
            menu: ContextMenu::default(),
            picking: Popup::default(),
            refused: None,
            dating: None,
            choosing: Popup::default(),
        }
    }

    /// How many rows the table has, as its title row says it.
    pub(crate) fn count(&self, cx: &App) -> String {
        let source = self.source.read(cx);
        let total = source
            .window()
            .map_or(source.record.rows, |page| page.total);
        text::count(total as usize, "row", "rows")
    }

    /// Observe the sheet `source`: carry what was drawn onto its rows as they
    /// land, and draw again.
    fn observe_sheet(source: &Entity<Table>, cx: &mut Context<Self>) -> Subscription {
        cx.observe(source, |this, _, cx| {
            this.land_edit(cx);
            cx.notify();
        })
    }

    /// Show the sheet the model holds for [`Self::sheet`], or the first where
    /// the table no longer has it, where another is shown.
    fn sync_sheet(&mut self, cx: &mut Context<Self>) {
        let workspace = self.workspace.read(cx);
        let held = workspace
            .sheet_entity(&self.table, self.sheet, cx)
            .or_else(|| workspace.sheet_entity(&self.table, None, cx));
        let Some(source) = held else {
            return;
        };
        if self.sheet.is_some()
            && workspace
                .sheet_entity(&self.table, self.sheet, cx)
                .is_none()
        {
            self.sheet = None;
        }
        if source == self.source {
            return;
        }
        self.commit_cell(cx);
        self.menu = ContextMenu::default();
        self.grid.range = None;
        self.grid.reveal = None;
        self.resizing = None;
        self.sizing = Sizing::default();
        self.shown.borrow_mut().clear();
        self.listed = None;
        self.frame = None;
        self.list.reset(0);
        self.horizontal.set_offset(gpui::point(px(0.), px(0.)));
        self.watch = Self::observe_sheet(&source, cx);
        source.update(cx, |table, cx| table.load(cx));
        self.source = source;
    }

    /// Show the sheet `sheet`.
    pub(crate) fn show_sheet(&mut self, sheet: u32, cx: &mut Context<Self>) {
        self.sheet = Some(sheet);
        self.sync_sheet(cx);
        cx.notify();
    }

    /// Select `range` of the sheet shown, in its own order, once the rows
    /// it spans are read.
    pub(crate) fn show_range(&mut self, range: Range, cx: &mut Context<Self>) {
        if self.source.read(cx).sort.is_some() {
            self.sort_rows(None, cx);
        }
        if let Some((_, last)) = range.rows {
            self.source
                .update(cx, |table, cx| table.reach(i64::from(last) + 1, cx));
        }
        self.reaching = Some(range);
        cx.notify();
    }

    /// Select the range [`Self::show_range`] asked for, where the rows it
    /// spans are read.
    fn reach_range(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(range) = self.reaching else {
            return;
        };
        let table = self.source.read(cx);
        if table.reading() || table.sort.is_some() {
            return;
        }
        let Some(page) = table.window() else {
            return;
        };
        let order = table.record.column_layout.order(&page.columns);
        let held = page.rows.len() as u32;
        let (first, last) = range.rows.unwrap_or((0, held.saturating_sub(1)));
        if last >= held && i64::from(held) < page.total {
            return;
        }
        self.reaching = None;
        let (from, to) = range
            .columns
            .unwrap_or((0, (order.len() as u32).saturating_sub(1)));
        if held == 0 || first >= held || from as usize >= order.len() {
            return;
        }
        let (last, to) = (last.min(held - 1), (to as usize).min(order.len() - 1));
        let at = |row: u32, column: usize| grid::Address {
            rowid: page.rows[row as usize].rowid,
            row: i64::from(row),
            column: page.columns[order[column]].name.clone(),
        };
        let (anchor, active) = (at(first, from as usize), at(last, to));
        let span = match (range.columns, range.rows) {
            (None, _) => grid::Span::Rows,
            (_, None) => grid::Span::Columns,
            _ => grid::Span::Cells,
        };
        self.select_span(active, anchor.clone(), span, window, cx);
        self.list.scroll_to_reveal_item(first as usize);
        self.grid.reveal = Some(anchor);
    }

    /// Queue `write` on the table itself rather than the sheet shown.
    fn write_book(
        &mut self,
        write: Write,
        cx: &mut Context<Self>,
    ) -> impl Future<Output = Result<Answer, String>> + use<> {
        let (entry, book) = (self.table.clone(), self.book.clone());
        self.workspace.update(cx, |workspace, cx| {
            workspace.write_sheet(&entry, Some(book), write, cx)
        })
    }

    /// The rows read so far, from the first.
    fn page<'a>(&self, cx: &'a App) -> Option<&'a Page> {
        self.source.read(cx).window()
    }

    fn sort_rows(&mut self, sort: Option<Sort>, cx: &mut Context<Self>) {
        self.commit_cell(cx);
        self.source.update(cx, |table, cx| table.set_sort(sort, cx));
        self.grid.range = None;
        self.list.scroll_to(ListOffset::default());
        cx.notify();
    }

    /// Point the field at `at`, filing whatever any pane had open first — so
    /// clicking straight from one cell to another never drops an edit.
    fn edit_cell(&mut self, at: Cell, window: &mut Window, cx: &mut Context<Self>) {
        let (root, view) = (self.root.clone(), cx.entity());
        window.defer(cx, move |window, cx| {
            let _ = root.update(cx, |root, cx| root.commit(cx));
            view.update(cx, |view, cx| {
                if view.cell.is_none() {
                    view.start_edit(at, window, cx);
                }
            });
        });
    }

    fn start_edit(&mut self, at: Cell, window: &mut Window, cx: &mut Context<Self>) {
        let article = self.is_article(&at, cx);
        if let Cell::Value { rowid, column } = &at {
            let kind = self
                .source
                .read(cx)
                .record
                .columns
                .iter()
                .find(|held| held.name == *column)
                .map(|held| held.kind);
            let held = self.page(cx).and_then(|page| {
                let ix = page.columns.iter().position(|held| held.name == *column)?;
                page.rows
                    .iter()
                    .find(|record| record.rowid == *rowid)?
                    .cells
                    .get(ix)
                    .cloned()
            });
            match kind {
                Some(ColType::Check) => {
                    let on = cells::checked(held.as_ref());
                    self.toggle_check(*rowid, column, on, cx);
                    return;
                }
                Some(ColType::Select) => {
                    let held = held.as_ref().and_then(Value::as_str).map(str::to_owned);
                    self.pick_option(*rowid, column, held.as_deref(), window, cx);
                    return;
                }
                Some(ColType::Date) => {
                    let seconds = held.as_ref().and_then(Value::as_i64);
                    self.pick_date(*rowid, column, seconds, window, cx);
                    return;
                }
                _ => {}
            }
        }
        let text = match &at {
            Cell::Value { rowid, column } => self
                .page(cx)
                .and_then(|page| {
                    let ix = page.columns.iter().position(|held| held.name == *column)?;
                    page.rows
                        .iter()
                        .find(|record| record.rowid == *rowid)?
                        .cells
                        .get(ix)
                })
                .map(text)
                .unwrap_or_default(),
            Cell::Head(name) => name.clone(),
            Cell::Option { previous, .. } => previous.clone().unwrap_or_default(),
            Cell::Fresh { .. } | Cell::Naming => String::new(),
            Cell::Sheet(id) => self
                .book
                .read(cx)
                .record
                .sheets
                .iter()
                .find(|sheet| sheet.id == *id)
                .map(|sheet| sheet.name.clone())
                .unwrap_or_default(),
        };
        if article && let Cell::Value { rowid, column } = &at {
            self.pick_article(*rowid, column, text, window, cx);
            return;
        }
        self.original = Some(text.clone());
        self.cell_field
            .update(cx, |field, cx| field.set_content(text, cx));
        self.revision = self.page(cx).map(|page| page.revision);
        self.cell = Some(at);
        window.focus(&self.cell_field.read(cx).focus_handle(cx), cx);
        cx.notify();
    }

    /// Queue what the field holds as a write, and let it go. Where the
    /// write fails and no field is held by then, the field is held on its
    /// cell again with the draft.
    pub(crate) fn commit_cell(&mut self, cx: &mut Context<Self>) {
        let Some(at) = self.cell.clone() else {
            return;
        };
        let text = self.cell_field.read(cx).content().to_string();
        if self.original.as_deref() == Some(&text) {
            self.drop_cell(cx);
            return;
        }
        let text = match at {
            Cell::Value { .. } => text,
            _ => text.trim().to_owned(),
        };
        match at {
            Cell::Fresh { column } => return self.file_fresh(column, text, cx),
            Cell::Naming => return self.file_naming(text, cx),
            _ => {}
        }
        let (original, draft, revision) = (self.original.clone(), text.clone(), self.revision);
        let write = match at.clone() {
            Cell::Value { rowid, column } => Write::Cells {
                edits: vec![Table::cell_edit(rowid, column, text)],
                revision,
            },
            Cell::Head(column) if !text.is_empty() => Write::Column {
                column,
                kind: None,
                rename: Some(text),
            },
            Cell::Option { column, previous } if !text.is_empty() => Write::Option {
                column,
                previous,
                name: text,
            },
            Cell::Sheet(sheet) if !text.is_empty() => {
                let written = self.write_book(Write::RenameSheet { sheet, name: text }, cx);
                self.drop_cell(cx);
                self.refused = None;
                cx.spawn(async move |this, cx| {
                    if let Err(why) = written.await {
                        let _ = this.update(cx, |this, cx| {
                            this.refused = Some(why);
                            cx.notify();
                        });
                    }
                })
                .detach();
                return;
            }
            _ => {
                self.drop_cell(cx);
                return;
            }
        };
        let written = self.written(write, cx);
        self.drop_cell(cx);
        self.refused = None;
        cx.spawn(async move |this, cx| {
            if let Err(why) = written.await {
                let _ = this.update(cx, |this, cx| {
                    this.refused = Some(why);
                    this.reopen(at, original, draft, revision, cx);
                });
            }
        })
        .detach();
    }

    /// Hold the field on `at` again with `draft` in it, where no field is
    /// held.
    fn reopen(
        &mut self,
        at: Cell,
        original: Option<String>,
        draft: String,
        revision: Option<Revision>,
        cx: &mut Context<Self>,
    ) {
        if self.cell.is_some() {
            return;
        }
        self.cell_field
            .update(cx, |field, cx| field.set_content(draft, cx));
        self.original = original;
        self.revision = revision;
        self.cell = Some(at);
        cx.notify();
    }

    /// Queue `write` on the table.
    fn write(&mut self, write: Write, cx: &mut Context<Self>) {
        drop(self.written(write, cx));
    }

    /// Queue `write` on the table; the future resolves to its answer. The
    /// paste's undo is let go.
    fn written(
        &mut self,
        write: Write,
        cx: &mut Context<Self>,
    ) -> impl Future<Output = Result<Answer, String>> + use<> {
        self.clipboard.undo = None;
        let (entry, source) = (self.table.clone(), self.source.clone());
        self.workspace.update(cx, |workspace, cx| {
            workspace.write_sheet(&entry, Some(source), write, cx)
        })
    }

    /// Once the page on screen is read at the revision the window's last
    /// write left, move what was drawn from a revision its writes alone
    /// moved the store from onto it: the open cell, and the selection where
    /// its row stays in place.
    fn land_edit(&mut self, cx: &App) {
        let table = self.source.read(cx);
        if table.reading() {
            return;
        }
        let Some(page) = table.window() else {
            return;
        };
        let to = page.revision;
        if table.written != Some(to) {
            return;
        }
        if self.revision.is_some_and(|revision| table.moved(revision)) {
            self.revision = Some(to);
        }
        let Some(range) = &mut self.grid.range else {
            return;
        };
        if !table.moved(range.revision) {
            return;
        }
        let kept = table.sort.is_none()
            && range
                .active
                .row
                .checked_sub(page.offset)
                .and_then(|index| page.rows.get(index as usize))
                .is_some_and(|row| row.rowid == range.active.rowid);
        if kept {
            range.revision = to;
        } else {
            self.grid.range = None;
        }
    }

    /// Let go of the field without filing it.
    fn drop_cell(&mut self, cx: &mut Context<Self>) {
        self.cell = None;
        self.original = None;
        self.revision = None;
        self.cell_field.update(cx, |field, cx| field.clear(cx));
        cx.notify();
    }

    fn commit_cell_action(&mut self, _: &CommitCell, window: &mut Window, cx: &mut Context<Self>) {
        self.commit_cell(cx);
        if self.grid.range.is_some() {
            window.focus(&self.grid.focus, cx);
        }
    }

    /// Drop the edit and leave what was there.
    fn dismiss_cell(&mut self, _: &DismissCell, window: &mut Window, cx: &mut Context<Self>) {
        self.refused = None;
        self.drop_cell(cx);
        if self.grid.range.is_some() {
            window.focus(&self.grid.focus, cx);
        }
    }

    /// Add a row at the end and open its cell in `column`.
    fn add_row(&mut self, column: String, window: &mut Window, cx: &mut Context<Self>) {
        self.commit_cell(cx);
        let added = self.written(Write::AddRows(1), cx);
        cx.spawn_in(window, async move |this, cx| {
            let Some(rowid) = added
                .await
                .ok()
                .and_then(|answer| answer.rows.first().copied())
            else {
                return;
            };
            let _ = this.update_in(cx, |this, window, cx| {
                let rows = this.source.read(cx).record.rows;
                this.source.update(cx, |table, cx| table.reach(rows, cx));
                this.list.scroll_to_end();
                this.edit_cell(Cell::Value { rowid, column }, window, cx);
            });
        })
        .detach();
    }

    /// A press on the first empty row's cell in `column`: a field for what
    /// is typed there, or, where the cell is chosen rather than typed, a new
    /// row with the cell open.
    fn fill_fresh(&mut self, column: &Column, window: &mut Window, cx: &mut Context<Self>) {
        match column.kind {
            ColType::Text | ColType::Number | ColType::Url => self.edit_cell(
                Cell::Fresh {
                    column: column.name.clone(),
                },
                window,
                cx,
            ),
            _ => self.add_row(column.name.clone(), window, cx),
        }
    }

    /// File what was typed into the first empty row under `column`: a row
    /// holding it. Nothing typed makes no row.
    fn file_fresh(&mut self, column: String, text: String, cx: &mut Context<Self>) {
        if text.is_empty() {
            self.drop_cell(cx);
            return;
        }
        let kind = self
            .source
            .read(cx)
            .record
            .columns
            .iter()
            .find(|held| held.name == column)
            .map(|held| held.kind);
        if let Some(Err(why)) = kind.map(|kind| kind.value(&Value::String(text.clone()))) {
            self.refused = Some(why);
            cx.notify();
            return;
        }
        self.drop_cell(cx);
        self.refused = None;
        let row = serde_json::Map::from_iter([(column, Value::String(text))]);
        self.write(Write::Insert(vec![row]), cx);
    }

    /// File the name typed over the first empty column: a text column by
    /// that name.
    fn file_naming(&mut self, name: String, cx: &mut Context<Self>) {
        if name.is_empty() {
            self.drop_cell(cx);
            return;
        }
        let taken = self
            .source
            .read(cx)
            .record
            .columns
            .iter()
            .any(|held| held.name.eq_ignore_ascii_case(&name));
        if taken {
            self.refused = Some(format!("There is a column named {name} already."));
            cx.notify();
            return;
        }
        self.drop_cell(cx);
        self.refused = None;
        let write = Write::Column {
            column: name,
            kind: Some(ColType::Text),
            rename: None,
        };
        self.write(write, cx);
    }

    fn delete_rows(&mut self, rowids: Vec<i64>, cx: &mut Context<Self>) {
        self.commit_cell(cx);
        self.write(Write::DeleteRows(rowids), cx);
    }

    fn move_row(
        &mut self,
        event: &drag::Drop<(), RowDrag>,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.source.read(cx).sort.is_none() {
            self.commit_cell(cx);
            let write = Write::MoveRow {
                row: event.item.id,
                after: event.after.as_ref().map(|row| row.id),
                before: event.before.as_ref().map(|row| row.id),
                revision: event.item.revision,
            };
            self.write(write, cx);
        }
    }

    fn retype_column(&mut self, column: &str, kind: ColType, cx: &mut Context<Self>) {
        self.commit_cell(cx);
        let write = Write::Column {
            column: column.to_owned(),
            kind: Some(kind),
            rename: None,
        };
        self.write(write, cx);
    }

    fn delete_column(&mut self, column: &str, cx: &mut Context<Self>) {
        self.commit_cell(cx);
        self.write(Write::DeleteColumn(column.to_owned()), cx);
    }

    /// The field, wired so a click anywhere else files it.
    ///
    /// gpui holds focus until something takes it, and `TextField` carries no
    /// blur policy of its own — it cannot know whether leaving means commit or
    /// cancel. Here it means commit, the same as `enter`.
    fn cell_editor(&self, cx: &mut Context<Self>) -> Div {
        div()
            .w_full()
            .child(self.cell_field.clone())
            .on_mouse_down_out(cx.listener(|this, _, _, cx| {
                this.commit_cell(cx);
            }))
    }

    fn finish_resize(&mut self, cx: &mut Context<Self>) {
        let Some(resize) = self.resizing.take() else {
            return;
        };
        if resize.current != resize.width {
            let write = Write::ColumnWidth {
                column: resize.column,
                width: f32::from(resize.current).round() as u32,
            };
            self.write(write, cx);
        }
        cx.notify();
    }

    fn set_column_format(&mut self, column: &str, format: ColumnFormat, cx: &mut Context<Self>) {
        self.commit_cell(cx);
        let write = Write::ColumnFormat {
            column: column.to_owned(),
            format,
        };
        self.write(write, cx);
    }

    fn move_column(
        &mut self,
        event: &drag::Drop<(), String>,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.commit_cell(cx);
        let write = Write::MoveColumn {
            column: event.item.clone(),
            after: event.after.clone(),
            before: event.before.clone(),
        };
        self.write(write, cx);
    }

    /// The edge at the right of a column's letter: dragged, it resizes the
    /// column; pressed twice, it fits the column to its rows read so far.
    fn column_grip(
        &self,
        ix: usize,
        column: String,
        width: Pixels,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let theme = Theme::of(cx).clone();
        let dragging = self
            .resizing
            .as_ref()
            .is_some_and(|resizing| resizing.column == column);
        theme
            .split_handle(Axis::Horizontal, SplitStyle::Ghost)
            .id(("column-resize", ix))
            .debug_selector(move || format!("table-resize-{ix}"))
            .absolute()
            .top_0()
            .right_0()
            .w(px(COLUMN_RESIZE_HIT))
            .justify_end()
            .group("column-resize")
            .child(
                div()
                    .w(px(1.))
                    .h_full()
                    .bg(if dragging { theme.caret } else { theme.border })
                    .group_hover("column-resize", |line| line.bg(theme.caret)),
            )
            .occlude()
            .on_mouse_down(
                MouseButton::Left,
                cx.listener({
                    let column = column.clone();
                    move |this, event: &gpui::MouseDownEvent, _, cx| {
                        this.resizing = Some(Resizing {
                            column: column.clone(),
                            start: event.position.x,
                            width,
                            current: width,
                        });
                        cx.stop_propagation();
                    }
                }),
            )
            .on_click(cx.listener({
                move |this, event: &ClickEvent, window, cx| {
                    cx.stop_propagation();
                    if event.click_count() > 1 {
                        this.fit_column(&column, window, cx);
                    }
                }
            }))
            .on_drag(ColumnResize(cx.entity().entity_id()), |_, _, _, cx| {
                cx.new(|_| Empty)
            })
    }

    /// Fit the column `column` to the widest of its header and its values
    /// read so far, and keep that width.
    fn fit_column(&mut self, column: &str, window: &mut Window, cx: &mut Context<Self>) {
        let Some(page) = self.page(cx) else { return };
        let mut sizing = Sizing::default();
        sizing.fit(
            &page.columns[..],
            Some(&page.rows),
            &self.source.read(cx).record.column_layout,
            window,
            cx,
        );
        let Some(&width) = sizing.fitted.get(column) else {
            return;
        };
        self.commit_cell(cx);
        self.write(
            Write::ColumnWidth {
                column: column.to_owned(),
                width: f32::from(width).round() as u32,
            },
            cx,
        );
    }

    /// One heading: the column's name, and the menu that changes what it is.
    fn heading(
        &self,
        ix: usize,
        kind: ColType,
        shape: &table::Column,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let theme = Theme::of(cx).clone();
        let column = shape.label.to_string();
        let sorted = self
            .source
            .read(cx)
            .sort
            .as_ref()
            .filter(|sort| sort.column == column)
            .map(|sort| !sort.descending);
        if matches!(&self.cell, Some(Cell::Head(column) | Cell::Option { column, .. }) if column == shape.label.as_ref())
        {
            // `header_cell` paints the label itself, so the shape handed to it
            // while editing carries none — otherwise the old name sits beside
            // the field that is rewriting it.
            let mut blank = shape.clone();
            blank.label = SharedString::default();
            return table::header_cell(&theme, &blank, None)
                .relative()
                .id(shape.label.clone())
                .child(self.cell_editor(cx));
        }
        let key = TableMenu::Column(shape.label.to_string());
        let name = shape.label.clone();
        let open = Rc::new(cx.listener(move |this, _: &(), window, cx| {
            cx.stop_propagation();
            this.open_column_menu(name.to_string(), kind, Place::Below, window, cx);
        }));
        let id = SharedString::from(format!("column-menu-{}", shape.label));
        let focus = window
            .use_keyed_state(id.clone(), cx, |_, cx| cx.focus_handle())
            .read(cx)
            .clone();
        let header = table::header_cell(&theme, shape, sorted)
            .relative()
            .debug_selector(move || format!("table-heading-{ix}"))
            .line_height(px(LINE));
        let header = focus::traversal(header)
            .id(shape.label.clone())
            .on_mouse_up(MouseButton::Right, {
                let open = open.clone();
                move |_, window, cx| open(&(), window, cx)
            });
        let header = focus::pressable(&theme, &focus, header, true, move |_, window, cx| {
            open(&(), window, cx)
        })
        .focus_visible(|style| style.bg(theme.element_hover));
        self.menu_trigger(header, key.clone(), cx)
            .children(self.menu_here(&key, id, window, cx))
    }

    /// Open the menu of the column `name` at `place`, or shut it where it is
    /// the one up.
    fn open_column_menu(
        &mut self,
        name: String,
        kind: ColType,
        place: Place,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let sorted = self
            .source
            .read(cx)
            .sort
            .as_ref()
            .filter(|sort| sort.column == name)
            .map(|sort| !sort.descending);
        self.toggle_menu(
            TableMenu::Column(name.clone()),
            place,
            move |this, _, cx| this.column_rows(name, kind, sorted, cx),
            window,
            cx,
        );
    }

    fn column_rows(
        &self,
        column: String,
        kind: ColType,
        sorted: Option<bool>,
        cx: &App,
    ) -> Vec<(Item, menu::Act<Self>)> {
        let default = ColumnDisplay::default();
        let display = self
            .source
            .read(cx)
            .record
            .column_layout
            .settings
            .get(&column)
            .unwrap_or(&default);
        let mut rows = Vec::new();
        for (label, ascending, icon) in [
            ("Sort ascending", true, icons::arrows::ArrowUp),
            ("Sort descending", false, icons::arrows::ArrowDown),
        ] {
            let column = column.clone();
            rows.push(menu::row::<Self>(
                Item::action(label)
                    .with_icon(icon)
                    .checked(sorted == Some(ascending)),
                move |this, _, cx| {
                    this.sort_rows(
                        Some(Sort {
                            column: column.clone(),
                            descending: !ascending,
                        }),
                        cx,
                    );
                },
            ));
        }
        if sorted.is_some() {
            rows.push(menu::row::<Self>(
                Item::action("Clear sort"),
                |this, _, cx| this.sort_rows(None, cx),
            ));
        }
        let name = column.clone();
        rows.push(menu::row::<Self>(
            Item::action("Rename column").with_icon(icons::text::SquarePen),
            move |this, window, cx| this.edit_cell(Cell::Head(name.clone()), window, cx),
        ));
        let types = ColType::ALL
            .iter()
            .map(|declared| {
                let declared = *declared;
                let column = column.clone();
                menu::row::<Self>(
                    Item::action(declared.label())
                        .with_icon(glyph(declared))
                        .checked(declared == kind),
                    move |this, _, cx| this.retype_column(&column, declared, cx),
                )
            })
            .collect();
        rows.push(menu::submenu("Column type", glyph(kind), types));
        let format = |label: String, current: bool, format: ColumnFormat| {
            let column = column.clone();
            menu::row::<Self>(Item::action(label).checked(current), move |this, _, cx| {
                this.set_column_format(&column, format, cx)
            })
        };
        match kind {
            ColType::Text => rows.push(format(
                "Wrap text".into(),
                display.wrap,
                ColumnFormat::Wrap(!display.wrap),
            )),
            ColType::Number => {
                let decimals = std::iter::once(None)
                    .chain((0..=MAX_DECIMAL_PLACES).map(Some))
                    .map(|places| {
                        format(
                            places.map_or_else(|| "Automatic".into(), |places| places.to_string()),
                            places == display.decimal_places,
                            ColumnFormat::DecimalPlaces(places),
                        )
                    })
                    .collect();
                rows.push(menu::submenu("Decimal places", icons::text::Hash, decimals));
            }
            ColType::Date => {
                let long = display.date_format == Some(DateFormat::Long);
                let formats = [
                    ("YYYY-MM-DD", Some(DateFormat::Iso), !long),
                    ("Month D, YYYY", Some(DateFormat::Long), long),
                ]
                .into_iter()
                .map(|(label, date, current)| {
                    format(label.into(), current, ColumnFormat::Date(date))
                })
                .collect();
                rows.push(menu::submenu("Date format", icons::time::Calendar, formats));
            }
            ColType::Select => {
                let add_column = column.clone();
                let mut options = vec![menu::row::<Self>(
                    Item::action("Add option").with_icon(icons::math::Plus),
                    move |this, window, cx| {
                        this.edit_cell(
                            Cell::Option {
                                column: add_column.clone(),
                                previous: None,
                            },
                            window,
                            cx,
                        )
                    },
                )];
                options.extend(display.select_options.iter().map(|option| {
                    let column = column.clone();
                    let option = option.clone();
                    menu::row::<Self>(
                        Item::action(option.clone()).with_icon(icons::text::SquarePen),
                        move |this, window, cx| {
                            this.edit_cell(
                                Cell::Option {
                                    column: column.clone(),
                                    previous: Some(option.clone()),
                                },
                                window,
                                cx,
                            )
                        },
                    )
                }));
                rows.push(menu::submenu("Edit options", glyph(kind), options));
            }
            _ => {}
        }
        rows.push(menu::row::<Self>(
            Item::action("Delete column").with_icon(icons::files::Trash),
            move |this, _, cx| this.delete_column(&column, cx),
        ));
        rows
    }

    /// One value: what is stored, or the field when it is being written.
    fn value(
        &self,
        address: grid::Address,
        column: &Column,
        held: Option<&Value>,
        reveal: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let theme = Theme::of(cx).clone();
        let rowid = address.rowid;
        if self.cell
            == Some(Cell::Value {
                rowid,
                column: column.name.clone(),
            })
        {
            return self.cell_editor(cx).into_any_element();
        }
        let display = self
            .source
            .read(cx)
            .record
            .column_layout
            .settings
            .get(&column.name);
        let wrap = column.kind == ColType::Text && display.is_some_and(|display| display.wrap);
        let Shown { contents, url } = self
            .shown
            .borrow_mut()
            .entry((rowid, column.name.clone()))
            .or_insert_with(|| {
                let contents: SharedString = held
                    .map(|value| display_text(value, column.kind, display))
                    .unwrap_or_default()
                    .into();
                let url = (column.kind == ColType::Url)
                    .then(|| url::Url::parse(&held.map(text).unwrap_or_default()).ok())
                    .flatten()
                    .filter(|url| matches!(url.scheme(), "http" | "https"));
                Shown { contents, url }
            })
            .clone();
        let select = column.kind == ColType::Select;
        let article = column.kind == ColType::Article;
        let date = column.kind == ColType::Date;
        let check = (column.kind == ColType::Check).then(|| cells::checked(held));
        let column = column.name.clone();
        let id = SharedString::from(format!("cell-{rowid}-{column}"));
        let dragging = address.clone();
        let target = address.clone();
        let view = cx.weak_entity();
        let cell = div()
            .id(id.clone())
            .debug_selector({
                let column = column.clone();
                move || format!("table-cell-{rowid}-{column}")
            })
            .w_full()
            .relative()
            .min_h(px(LINE))
            .when(!wrap, |cell| cell.truncate())
            .cursor_pointer()
            .text_style(TextStyle::Body)
            .line_height(px(LINE))
            .text_color(theme.text)
            .when(reveal, |cell| cell.child(self.reveal_cell(cx)))
            .flex()
            .items_center()
            .map(|cell| {
                if let Some(picker) = self.date_picker(rowid, &column) {
                    return cell.child(picker);
                }
                match check {
                    Some(on) => return cell.child(self.checkbox(rowid, &column, on, cx)),
                    None if article && !contents.is_empty() => {
                        return cell.child(self.article_chip(rowid, &column, contents.clone(), cx));
                    }
                    None => {}
                }
                cell.child(
                    div()
                        .min_w_0()
                        .flex_1()
                        .when(!wrap, |value| value.truncate())
                        .child(contents),
                )
            })
            .children(
                article
                    .then(|| self.article_picker(rowid, &column))
                    .flatten(),
            )
            .children(select.then(|| self.option_picker(rowid, &column)).flatten())
            .when(select, |cell| {
                cell.child(
                    icons::icon(icons::arrows::ChevronDown)
                        .size(px(12.))
                        .flex_none()
                        .text_color(theme.text_muted),
                )
            })
            .when_some(url, |cell, url| {
                cell.child(
                    theme
                        .ghost("table-open-url")
                        .flex_none()
                        .child(
                            icons::icon(icons::arrows::ExternalLink)
                                .size(px(12.))
                                .text_color(theme.text_muted),
                        )
                        .with_tooltip(|window, cx| Tooltip::text("Open link", window, cx))
                        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                        .on_click(move |_, window, cx| {
                            cx.stop_propagation();
                            link::Links::open(Link::new(url.as_str(), None), window, cx);
                        }),
                )
            })
            .on_click(cx.listener(move |this, event: &ClickEvent, window, cx| {
                this.commit_cell(cx);
                let extend = event.modifiers().shift;
                this.select_cell(address.clone(), extend, window, cx);
                if !extend && (event.click_count() > 1 || select || article || date) {
                    this.edit_cell(
                        Cell::Value {
                            rowid,
                            column: column.clone(),
                        },
                        window,
                        cx,
                    );
                }
            }))
            .on_drag(
                grid::GridDrag(cx.entity().entity_id()),
                move |_, _, window, cx| {
                    view.update(cx, |this, cx| {
                        this.commit_cell(cx);
                        this.select_cell(dragging.clone(), false, window, cx);
                    })
                    .ok();
                    cx.new(|_| Empty)
                },
            )
            .on_drag_move(cx.listener(
                move |this, event: &DragMoveEvent<grid::GridDrag>, window, cx| {
                    let position = event.event.position;
                    if event.drag(cx).0 == cx.entity().entity_id()
                        && this.cell.is_none()
                        && event.bounds.contains(&position)
                        // Not where the cell has scrolled under the numbers.
                        && this.frame.as_ref().is_some_and(|frame| {
                            position.x >= this.list.viewport_bounds().left() + frame.gutter
                        })
                        && this.list.viewport_bounds().contains(&position)
                        && this
                            .grid
                            .range
                            .as_ref()
                            .is_some_and(|range| range.active != target)
                    {
                        this.select_cell(target.clone(), true, window, cx);
                    }
                },
            ));
        cell.into_any_element()
    }

    /// Row `ix` of the sheet: a row of the page, the line that reads further
    /// once the list reaches the rows read, or an empty row past the last.
    fn grid_row(&mut self, ix: usize, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let theme = Theme::of(cx).clone();
        let Some(frame) = self.frame.clone() else {
            return Empty.into_any_element();
        };
        let held = self
            .page(cx)
            .filter(|_| frame.revision.is_some())
            .and_then(|page| page.rows.get(ix))
            .map(|row| (row.rowid, row.cells.clone()));
        if held.is_none() && !frame.complete {
            // The list reached the end of the rows read: read further.
            let source = self.source.clone();
            cx.defer(move |cx| source.update(cx, |table, cx| table.more(cx)));
            return div()
                .w_full()
                .px(px(table::CELL_X))
                .h(px(LINE + 2. * table::CELL_Y))
                .flex()
                .items_center()
                .border_t_1()
                .border_color(theme.border.opacity(0.6))
                .text_style(TextStyle::Body)
                .text_color(theme.text_faint)
                .child("Loading rows…")
                .into_any_element();
        }
        let row = ix as i64;
        let selected = frame
            .limits
            .as_ref()
            .is_some_and(|(rows, _)| held.is_some() && rows.contains(&row));
        let number = table::index_cell(&theme, (ix + 1).to_string(), selected)
            .id(("row-number", ix))
            .w(frame.gutter)
            .border_r_1()
            .border_color(theme.border)
            .when(ix > 0, |number| {
                number.border_t_1().border_color(theme.border.opacity(0.6))
            });
        let blanks = frame.declared.len() - frame.order.len();
        let blank = || div().h(px(LINE)).into_any_element();
        let Some((rowid, held)) = held.as_ref() else {
            // A row being added draws what was typed into it; the first
            // empty row after those takes what is typed into it.
            let adding = ix
                .checked_sub(frame.held)
                .and_then(|at| frame.adding.get(at))
                .map(|adding| {
                    let layout = &self.source.read(cx).record.column_layout;
                    frame
                        .columns
                        .iter()
                        .zip(adding)
                        .map(|(column, value)| {
                            display_text(value, column.kind, layout.settings.get(&column.name))
                        })
                        .collect::<Vec<_>>()
                });
            let first = ix == frame.held + frame.adding.len();
            let mut cells: Vec<AnyElement> = frame
                .order
                .iter()
                .map(|&column_ix| {
                    let column = &frame.columns[column_ix];
                    if let Some(adding) = &adding {
                        let text = adding.get(column_ix).cloned().unwrap_or_default();
                        return div()
                            .h(px(LINE))
                            .truncate()
                            .text_style(TextStyle::Body)
                            .line_height(px(LINE))
                            .text_color(theme.text)
                            .child(text)
                            .into_any_element();
                    }
                    let fresh = Cell::Fresh {
                        column: column.name.clone(),
                    };
                    if !first {
                        return blank();
                    }
                    if self.cell.as_ref() == Some(&fresh) {
                        return self.cell_editor(cx).into_any_element();
                    }
                    let column = column.clone();
                    div()
                        .id(SharedString::from(format!("fresh-{}", column.name)))
                        .debug_selector({
                            let name = column.name.clone();
                            move || format!("table-fresh-{name}")
                        })
                        .w_full()
                        .h(px(LINE))
                        .cursor_text()
                        .on_click(cx.listener(move |this, _, window, cx| {
                            this.commit_cell(cx);
                            this.fill_fresh(&column, window, cx);
                        }))
                        .into_any_element()
                })
                .collect();
            cells.extend((0..blanks).map(|_| blank()));
            let line = table::sheet_row(&theme, &frame.declared, ix == 0, cells, |_| false)
                .relative()
                .children(self.column_lines(&frame.declared, &theme));
            return self
                .sheet_row(ix, number.into_any_element(), line, &frame)
                .into_any_element();
        };
        let mut cells: Vec<AnyElement> = Vec::with_capacity(frame.declared.len());
        for &column_ix in &frame.order {
            let column = &frame.columns[column_ix];
            let address = grid::Address {
                rowid: *rowid,
                row,
                column: column.name.clone(),
            };
            let reveal = frame.reveal.as_ref() == Some(&address);
            cells.push(self.value(address, column, held.get(column_ix), reveal, cx));
        }
        cells.extend((0..blanks).map(|_| blank()));
        let (rowid, manual) = (*rowid, frame.manual);
        let key = TableMenu::Row(rowid);
        let number = number
            .debug_selector(move || format!("table-row-number-{rowid}"))
            .cursor_pointer()
            .on_click(cx.listener(move |this, event: &ClickEvent, window, cx| {
                this.commit_cell(cx);
                this.select_row(row, event.modifiers().shift, window, cx);
            }))
            .children(self.menu_here(&key, format!("row-menu-{rowid}"), window, cx));
        let number = self.menu_trigger(number, key, cx);
        // Rows come with a page, and a page with its revision.
        let number = match (frame.revision, manual) {
            (Some(revision), true) => self
                .row_drag
                .handle(
                    RowDrag {
                        id: rowid,
                        revision,
                    },
                    number,
                )
                .into_any_element(),
            _ => number.into_any_element(),
        };
        let wraps = wrapping(&self.source.read(cx).record.column_layout, &frame.columns);
        let line = table::sheet_row(&theme, &frame.declared, ix == 0, cells, &wraps)
            .relative()
            .children(self.column_lines(&frame.declared, &theme))
            .children(frame.selection_marks(row, &theme));
        self.sheet_row(ix, number, line, &frame)
            .when(frame.revision.is_some(), |line| {
                line.on_mouse_down(
                    MouseButton::Right,
                    cx.listener(move |this, event, window, cx| {
                        this.row_pressed(rowid, manual, event, window, cx)
                    }),
                )
            })
            .into_any_element()
    }

    /// A row of the sheet: its number, pinned at the left, then its cells,
    /// which scroll sideways with every other row and the header.
    fn sheet_row(&self, ix: usize, number: AnyElement, line: Div, frame: &Frame) -> Div {
        div().w_full().flex().flex_row().child(number).child(
            div()
                .id(("row-cells", ix))
                .flex_1()
                .min_w_0()
                .overflow_x_hidden()
                .track_scroll(&self.horizontal)
                .child(line.w(frame.width)),
        )
    }

    /// Select the row at `row` in the sheet, on its first cell; with
    /// `extend`, every row from the selection's to it.
    fn select_row(&mut self, row: i64, extend: bool, window: &mut Window, cx: &mut Context<Self>) {
        let from = self
            .selection(cx)
            .filter(|_| extend)
            .map_or(row, |range| match range.span {
                grid::Span::Rows => range.anchor.row,
                _ => range.active.row,
            });
        let Some(page) = self.page(cx) else { return };
        let order = self
            .source
            .read(cx)
            .record
            .column_layout
            .order(&page.columns);
        let (Some(&first), Some(&last)) = (order.first(), order.last()) else {
            return;
        };
        let at = |row: i64, ix: usize| {
            Some(grid::Address {
                rowid: page.rows.get(usize::try_from(row).ok()?)?.rowid,
                row,
                column: page.columns[ix].name.clone(),
            })
        };
        let (Some(anchor), Some(active)) = (at(from, last), at(row, first)) else {
            return;
        };
        self.select_span(anchor, active, grid::Span::Rows, window, cx);
    }

    /// Select the column `column`, over the rows read so far, on its first
    /// cell; with `extend`, every column from the selection's to it.
    fn select_column(
        &mut self,
        column: String,
        extend: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let from =
            self.selection(cx)
                .filter(|_| extend)
                .map_or(column.clone(), |range| match range.span {
                    grid::Span::Columns => range.anchor.column,
                    _ => range.active.column,
                });
        let Some(page) = self.page(cx) else { return };
        let (Some(first), Some(last)) = (page.rows.first(), page.rows.last()) else {
            return;
        };
        let anchor = grid::Address {
            rowid: last.rowid,
            row: page.rows.len() as i64 - 1,
            column: from,
        };
        let active = grid::Address {
            rowid: first.rowid,
            row: 0,
            column,
        };
        self.select_span(anchor, active, grid::Span::Columns, window, cx);
    }

    /// The rows of the selection, by id, where it is whole rows and takes in
    /// the row `rowid`.
    fn selected_rows(&self, rowid: i64, cx: &App) -> Option<Vec<i64>> {
        let range = self
            .selection(cx)
            .filter(|range| range.span == grid::Span::Rows)?;
        let page = self.page(cx)?;
        let (a, b) = (range.anchor.row, range.active.row);
        let rows: Vec<i64> = page
            .rows
            .get(usize::try_from(a.min(b)).ok()?..=usize::try_from(a.max(b)).ok()?)?
            .iter()
            .map(|row| row.rowid)
            .collect();
        rows.contains(&rowid).then_some(rows)
    }

    /// The line at the right edge of each column but the last, drawn
    /// in a row so it ends with the rows. The column being resized shows its
    /// line in the caret's colour.
    fn column_lines(&self, declared: &[table::Column], theme: &Theme) -> Vec<AnyElement> {
        let mut edge = px(0.);
        declared[..declared.len().saturating_sub(1)]
            .iter()
            .map(|column| {
                let table::Width::Fixed(width) = column.width else {
                    unreachable!("table columns have measured widths");
                };
                edge += width;
                let dragging = self
                    .resizing
                    .as_ref()
                    .is_some_and(|resize| resize.column == column.label.as_ref());
                div()
                    .absolute()
                    .top_0()
                    .bottom_0()
                    .left(edge - px(1.))
                    .w(px(1.))
                    .bg(if dragging {
                        theme.caret
                    } else {
                        theme.border.opacity(0.6)
                    })
                    .into_any_element()
            })
            .collect()
    }
}

impl Render for TableView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.sync_sheet(cx);
        self.reach_range(window, cx);
        let theme = Theme::of(cx).clone();
        // While the first page is read the table stands on its record: its
        // header and its count, with no rows, so nothing moves when they land.
        let source = self.source.read(cx);
        let held = match self.page(cx) {
            Some(page) => Some((
                page.columns.clone(),
                page.rows.len(),
                page.total,
                Some(page.revision),
            )),
            None if source.error.is_none() => {
                Some((source.record.columns.clone(), 0, source.record.rows, None))
            }
            None => None,
        };
        let Some((columns, held_rows, total, revision)) = held else {
            return div()
                .flex_1()
                .px(px(INSET))
                .py(px(20.))
                .text_color(theme.danger)
                .child(
                    self.source
                        .read(cx)
                        .error
                        .clone()
                        .unwrap_or_else(|| "Table could not be loaded".into()),
                )
                .into_any_element();
        };

        let detached = match &self.cell {
            Some(Cell::Value { rowid, column }) => {
                !self
                    .page(cx)
                    .is_some_and(|page| page.rows.iter().any(|row| row.rowid == *rowid))
                    || !columns.iter().any(|held| held.name == *column)
            }
            Some(Cell::Head(column) | Cell::Option { column, .. }) => {
                !columns.iter().any(|held| held.name == *column)
            }
            _ => false,
        };

        let layout = &self.source.read(cx).record.column_layout;
        let order = layout.order(&columns);
        let selection = self.grid.range.as_ref().filter(|range| {
            revision
                .is_some_and(|revision| range.current(revision, self.source.read(cx).sort.as_ref()))
        });
        let limits = selection.and_then(|range| range.limits(&columns, &order));
        let reveal = self.grid.reveal.clone();
        self.sizing.fit(
            &columns,
            self.source
                .read(cx)
                .window()
                .map(|page| page.rows.as_slice()),
            layout,
            window,
            cx,
        );
        let (mut declared, _) =
            self.sizing
                .columns(&columns, &order, layout, self.resizing.as_ref(), px(0.));
        let count = columns.len();
        let used: Pixels = declared.iter().map(measure).sum();
        // Empty columns to Z, and on past the window's edge.
        let viewport = window.viewport_size();
        let room = (f32::from(viewport.width - used) / BLANK_WIDTH)
            .ceil()
            .max(0.) as usize;
        let blanks = SHEET_COLUMNS.saturating_sub(count).max(room).max(1);
        declared.extend(
            (0..blanks).map(|_| table::Column::new("", table::Width::Fixed(px(BLANK_WIDTH)))),
        );
        let width = used + px(BLANK_WIDTH) * blanks as f32;
        // Empty rows past the last, down past the window's edge.
        let complete = revision.is_none() || held_rows as i64 >= total;
        let adding: Vec<Vec<Value>> = match complete {
            true => self
                .source
                .read(cx)
                .adding()
                .map(|row| {
                    columns
                        .iter()
                        .map(|column| {
                            row.get(&column.name)
                                .map(|value| column.kind.value(value).unwrap_or(value.clone()))
                                .unwrap_or(Value::Null)
                        })
                        .collect()
                })
                .collect(),
            false => Vec::new(),
        };
        let line = LINE + 2. * table::CELL_Y + 1.;
        let fill = (f32::from(viewport.height) / line).ceil() as usize;
        let shown_rows = held_rows + adding.len();
        let items = match complete {
            true => shown_rows + fill.saturating_sub(shown_rows).max(1),
            false => held_rows + 1,
        };
        let digits = items.to_string().len() as f32;
        let gutter = px(GUTTER.max(16. + GUTTER_DIGIT * digits));

        let selected = |ix: usize| {
            ix < count
                && limits
                    .as_ref()
                    .is_some_and(|(_, columns)| columns.contains(&ix))
        };
        let letters: Vec<AnyElement> = declared
            .iter()
            .enumerate()
            .map(|(ix, shape)| {
                let cell = table::index_cell(&theme, Range::letter(ix as u32), selected(ix))
                    .debug_selector(move || format!("table-letter-{ix}"))
                    .w(measure(shape))
                    .h(px(BAND))
                    .border_r_1()
                    .border_b_1()
                    .border_color(theme.border);
                let Some(column) = order.get(ix).map(|&index| columns[index].clone()) else {
                    return cell.into_any_element();
                };
                let (name, kind) = (column.name.clone(), column.kind);
                let table::Width::Fixed(width) = shape.width else {
                    unreachable!("table columns have measured widths");
                };
                let cell = cell
                    .relative()
                    .child(self.column_grip(ix, name.clone(), width, cx))
                    .id(("column-letter", ix))
                    .cursor_pointer()
                    .on_click(cx.listener({
                        let name = name.clone();
                        move |this, event: &ClickEvent, window, cx| {
                            this.commit_cell(cx);
                            this.select_column(name.clone(), event.modifiers().shift, window, cx);
                        }
                    }))
                    .on_mouse_down(
                        MouseButton::Right,
                        cx.listener(move |this, event: &gpui::MouseDownEvent, window, cx| {
                            cx.stop_propagation();
                            this.commit_cell(cx);
                            this.open_column_menu(
                                name.clone(),
                                kind,
                                Place::At(event.position),
                                window,
                                cx,
                            );
                        }),
                    );
                self.column_drag
                    .handle(column.name, cell)
                    .into_any_element()
            })
            .collect();

        let mut headings: Vec<AnyElement> = Vec::with_capacity(declared.len());
        for (ix, &index) in order.iter().enumerate() {
            let kind = columns[index].kind;
            headings.push(
                self.heading(ix, kind, &declared[ix], window, cx)
                    .into_any_element(),
            );
        }
        for (blank, shape) in declared[count..].iter().enumerate() {
            let heading = table::header_cell(&theme, shape, None)
                .border_r_1()
                .border_color(theme.border.opacity(0.6));
            let heading = match (blank, &self.cell) {
                (0, Some(Cell::Naming)) => heading.child(self.cell_editor(cx)).into_any_element(),
                (0, _) => heading
                    .id("name-column")
                    .debug_selector(|| "table-name-column".into())
                    .cursor_text()
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.commit_cell(cx);
                        this.edit_cell(Cell::Naming, window, cx);
                    }))
                    .into_any_element(),
                _ => heading.cursor_default().into_any_element(),
            };
            headings.push(heading);
        }

        let manual = self.source.read(cx).sort.is_none();
        let widths: Vec<Pixels> = declared[..count].iter().map(measure).collect();
        // The list keeps the heights it measured until what a row holds or
        // how wide its columns are changes.
        let listed = Listed {
            revision,
            drawn: self.source.read(cx).drawn,
            sort: self.source.read(cx).sort.clone(),
            widths,
        };
        let old_items = self.list.item_count();
        if self.listed.as_ref() == Some(&listed)
            && let Some(frame) = &self.frame
            && !frame.complete
            && frame.held < held_rows
        {
            self.list.splice(frame.held..old_items, items - frame.held);
        } else if old_items != items {
            let top = self.list.logical_scroll_top();
            self.list.reset(items);
            self.list.scroll_to(top);
        } else if self.listed.as_ref() != Some(&listed) {
            self.list.remeasure();
        }
        if old_items != items || self.listed.as_ref() != Some(&listed) {
            self.shown.borrow_mut().clear();
        }
        self.listed = Some(listed);
        self.frame = Some(Rc::new(Frame {
            columns: columns.clone(),
            order: order.clone(),
            declared: declared.clone(),
            revision,
            active: selection.map(|range| range.active.clone()),
            limits,
            span: selection.map_or(grid::Span::Cells, |range| range.span),
            reveal,
            manual,
            held: held_rows,
            complete,
            adding,
            gutter,
            width,
        }));

        let corner = div()
            .flex_none()
            .w(gutter)
            .flex()
            .flex_col()
            .child(
                table::index_cell(&theme, "", false)
                    .w(gutter)
                    .h(px(BAND))
                    .border_r_1()
                    .border_b_1()
                    .border_color(theme.border),
            )
            .child(
                table::index_cell(&theme, "", false)
                    .flex_1()
                    .w(gutter)
                    .border_r_1()
                    .border_b_1()
                    .border_color(theme.border),
            );
        let header = div()
            .w(width)
            .flex()
            .flex_col()
            .child(div().flex().flex_row().children(letters))
            .child(table::header(&theme).w(width).children(headings));
        let header = div()
            .id("table-header")
            .flex_1()
            .min_w_0()
            .overflow_x_hidden()
            .track_scroll(&self.horizontal)
            .child(
                self.column_drag
                    .region("table-columns", (), Axis::Horizontal, header)
                    .w(width)
                    .feedback(drag::Feedback::Indicator)
                    .track_scroll(&self.horizontal)
                    .on_drop(cx.listener(Self::move_column)),
            );
        let body = div()
            .debug_selector(|| "table-body".into())
            .relative()
            .flex_1()
            .min_h_0()
            .flex()
            .flex_col()
            .child(self.rows.clone());
        let sheet = div()
            .debug_selector(|| "table-grid".into())
            .relative()
            .flex_1()
            .min_w_0()
            .min_h_0()
            .flex()
            .flex_col()
            .child(scrollbars::take_sideways(&self.horizontal, &self.sideways))
            .child(
                div()
                    .flex_none()
                    .flex()
                    .flex_row()
                    .child(corner)
                    .child(header),
            )
            // The region wraps the rows in a box of its own, sized here so
            // the list is held to what the sheet leaves it and scrolls.
            .child(
                self.row_drag
                    .region("table-row-order", (), Axis::Vertical, body)
                    .flex_1()
                    .min_h_0()
                    .flex()
                    .flex_col()
                    .track_scroll(&self.list)
                    .feedback(drag::Feedback::Indicator)
                    .on_drop(cx.listener(Self::move_row)),
            )
            .child(scrollbars::Overlay::new(
                "table-vertical",
                &self.list,
                Axis::Vertical,
            ))
            .child(scrollbars::Overlay::new(
                "table-horizontal",
                &self.horizontal,
                Axis::Horizontal,
            ));

        let bar = self.sheet_bar(window, cx);
        div()
            .id("table-view")
            .key_context(grid::CONTEXT)
            .track_focus(&self.grid.focus)
            .flex_1()
            .min_w_0()
            .min_h_0()
            .flex()
            .flex_col()
            .on_drag_move(cx.listener(|this, event: &DragMoveEvent<ColumnResize>, _, cx| {
                if event.drag(cx).0 != cx.entity().entity_id() {
                    return;
                }
                if let Some(resizing) = &mut this.resizing {
                    let width = (resizing.width + event.event.position.x - resizing.start)
                        .max(px(MIN_COLUMN_WIDTH));
                    resizing.current = width;
                    cx.notify();
                }
            }))
            .on_mouse_up(MouseButton::Left, cx.listener(|this, _, _, cx| {
                this.finish_resize(cx);
            }))
            .on_mouse_up_out(MouseButton::Left, cx.listener(|this, _, _, cx| {
                this.finish_resize(cx);
            }))
            .on_action(cx.listener(Self::commit_cell_action))
            .on_action(cx.listener(Self::dismiss_cell))
            .on_action(cx.listener(Self::step_grid))
            .on_action(cx.listener(Self::select_active_row))
            .on_action(cx.listener(Self::select_active_column))
            .on_action(cx.listener(Self::edit_grid_cell))
            .on_action(cx.listener(Self::copy_cells))
            .on_action(cx.listener(Self::paste_cells))
            .on_action(cx.listener(Self::undo_paste))
            .when(detached, |element| element.child(
                div().px(px(INSET)).py(px(12.)).flex().flex_col().gap(px(8.))
                    .child(div().text_style(TextStyle::Callout).text_color(theme.danger).child("This cell is no longer shown. Copy your text or press Escape to discard it."))
                    .child(self.cell_editor(cx))
            ))
            .when_some(self.refused.clone().or_else(|| self.clipboard.error.clone()).or_else(|| self.source.read(cx).error.clone()), |element, error| {
                element.child(
                    div()
                        .px(px(INSET))
                        .py(px(8.))
                        .text_style(TextStyle::Callout)
                        .text_color(theme.danger)
                        .child(error),
                )
            })
            .child(sheet)
            .child(bar)
            .into_any_element()
    }
}

/// A declared column's width.
fn measure(column: &table::Column) -> Pixels {
    match column.width {
        table::Width::Fixed(width) => width,
        table::Width::Flex(_) => px(0.),
    }
}

/// The mark for what a column holds. A menu of four bare labels asks you to
/// read where a glyph would have told you.
fn glyph(kind: ColType) -> &'static [u8] {
    match kind {
        ColType::Text => icons::text::Type,
        ColType::Number => icons::text::Hash,
        ColType::Date => icons::time::Calendar,
        ColType::Check => icons::text::ListChecks,
        ColType::Url => icons::arrows::ExternalLink,
        ColType::Select => icons::text::ListFilter,
        ColType::Article => icons::files::FileText,
    }
}

/// One value as it reads in a cell. An empty cell is drawn as nothing rather
/// than as `null` — a blank is what absence looks like in a grid.
pub(crate) fn text(value: &Value) -> String {
    match value {
        Value::Null => String::new(),
        Value::String(s) => s.clone(),
        other => other.to_string(),
    }
}

fn display_text(value: &Value, kind: ColType, display: Option<&ColumnDisplay>) -> String {
    match kind {
        ColType::Number => {
            if let Some(places) = display.and_then(|display| display.decimal_places)
                && let Value::Number(number) = value
            {
                let places = usize::from(places.min(MAX_DECIMAL_PLACES));
                if number.is_i64() || number.is_u64() {
                    return match places {
                        0 => number.to_string(),
                        _ => format!("{number}.{}", "0".repeat(places)),
                    };
                }
                if let Some(number) = number.as_f64() {
                    return format!("{number:.places$}");
                }
            }
        }
        ColType::Date => {
            if let Some(date) = value
                .as_i64()
                .and_then(|seconds| chrono::DateTime::from_timestamp(seconds, 0))
            {
                return date
                    .format(match display.and_then(|display| display.date_format) {
                        Some(DateFormat::Long) => "%B %-d, %Y",
                        Some(DateFormat::Iso) | None => "%Y-%m-%d",
                    })
                    .to_string();
            }
        }
        ColType::Url => {
            let link = text(value);
            for scheme in ["https://", "http://"] {
                if let Some(rest) = link.strip_prefix(scheme) {
                    return rest.to_owned();
                }
            }
            return link;
        }
        _ => {}
    }
    text(value)
}

fn wrapping<'a>(
    layout: &ColumnLayout,
    columns: &'a [Column],
) -> impl Fn(&table::Column) -> bool + use<'a> {
    let wrapped: BTreeSet<_> = columns
        .iter()
        .filter(|column| {
            column.kind == ColType::Text
                && layout
                    .settings
                    .get(&column.name)
                    .is_some_and(|display| display.wrap)
        })
        .map(|column| column.name.as_str())
        .collect();
    move |column| wrapped.contains(column.label.as_ref())
}

#[cfg(test)]
#[path = "../../../tests/unit/table_editing.rs"]
mod editing_tests;

#[cfg(test)]
#[path = "../../../tests/unit/table_layout.rs"]
mod layout_tests;

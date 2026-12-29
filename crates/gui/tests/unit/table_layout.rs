use crate::{
    model::{host::Host, project::Project, settings::Settings, state::State, workspace::Workspace},
    view::table::{self, Cell, Sizing, TablePreview, TableView},
};
use artifact::{
    table::{ColType, Column, Table, rows::Page},
    testing::Scratch,
};
use bezel::{
    gpui::{
        self, AppContext as _, ClipboardItem, Entity, Modifiers, MouseButton, ScrollDelta,
        ScrollEvent, ScrollSource, TestAppContext, VisualTestContext, WeakEntity, point, px, size,
    },
    theme::{Appearance, Theme},
    ui::{focus, input, menu},
};
use protocol::tables::Handler as _;
use runtime::Runtime;
use std::path::PathBuf;

const STORIES: &str = "stories";

struct Directory(Scratch);

impl Directory {
    /// Run `f` on the runtime with the project's project.
    fn run<T>(&self, cx: &mut VisualTestContext, f: impl FnOnce(&mut Runtime, PathBuf) -> T) -> T {
        let project = self.0.path().to_path_buf();
        cx.update(|_, cx| Host::local(cx, |runtime| f(runtime, project)))
    }

    /// The table `stories` as the runtime reads it.
    fn stories(&self, cx: &mut VisualTestContext) -> Table {
        self.run(cx, |runtime, project| runtime.tables().list_tables(project))
            .unwrap()
            .into_iter()
            .find(|table| table.key == STORIES)
            .unwrap()
    }

    /// The first `limit` rows of `stories`, in its own order.
    fn read(&self, cx: &mut VisualTestContext, limit: i64) -> Page {
        self.run(cx, |runtime, project| {
            runtime
                .tables()
                .page(project, STORIES.into(), None, 0, limit)
        })
        .unwrap()
    }

    /// Run `sql` on the project's database as another writer.
    fn write(&self, sql: &str) {
        rusqlite::Connection::open(self.0.path().join(".cydonia/data.db"))
            .unwrap()
            .execute_batch(sql)
            .unwrap();
    }
}

fn open(
    cx: &mut TestAppContext,
    columns: usize,
    width: f32,
) -> (Directory, Entity<TableView>, VisualTestContext) {
    let scratch = Scratch::new("table-layout");
    let path = scratch.path().to_path_buf();
    let columns: Vec<_> = (0..columns)
        .map(|ix| Column {
            name: format!("Field {ix}"),
            kind: ColType::Text,
        })
        .collect();
    cx.update(|cx| {
        Theme::install(Appearance::Dark, cx);
        input::init(cx);
        focus::init(cx);
        menu::init(cx);
        cx.bind_keys(table::bindings());
    });
    let mut settings = Settings::default();
    settings.features.tables = true;
    let workspace = cx.new(|cx| Workspace::new(settings, State::default(), cx));
    cx.update(|cx| {
        Host::local(cx, |runtime| {
            let project = path.clone();
            let key = runtime
                .tables()
                .create_table(project.clone(), "Stories".into(), None, columns)
                .unwrap()
                .key;
            runtime.tables().add_rows(project, key, 20).unwrap();
        })
    });
    let (entry, source) = workspace.update(cx, |workspace, cx| {
        let id = workspace.intern(crate::model::project::Machine::Local, &path);
        workspace.projects.push(Project::new(
            id,
            crate::model::project::Machine::Local,
            protocol::project::Project::new(path.clone()),
        ));
        workspace.list_tables(id, cx);
        let entry = workspace.table_member(0, 0).unwrap().into_entry().unwrap();
        let source = workspace.table_entity(&entry).unwrap().clone();
        (entry, source)
    });
    let window = cx.add_window(|_, cx| {
        TableView::new(entry, workspace, WeakEntity::new_invalid(), source, cx)
    });
    let view = window.root(cx).unwrap();
    let mut visual = VisualTestContext::from_window(window.into(), cx);
    visual.simulate_resize(size(px(width), px(400.)));
    settle(&mut visual);
    (Directory(scratch), view, visual)
}

/// Draw until the pages asked for have arrived and been drawn.
fn settle(cx: &mut VisualTestContext) {
    for _ in 0..6 {
        cx.update(|_, cx| Host::settle(cx));
        cx.update(|window, _| window.refresh());
        cx.run_until_parked();
    }
}

#[gpui::test]
fn a_column_header_opens_its_menu_by_click_or_keyboard(cx: &mut TestAppContext) {
    let (_directory, view, mut cx) = open(cx, 2, 600.);
    let header = cx.debug_bounds("table-heading-0").unwrap().center();
    let assert_open = |cx: &VisualTestContext, column: &str| {
        view.read_with(cx, |view, _| {
            assert!(matches!(
                view.menu.key(),
                Some(table::TableMenu::Column(name)) if name == column
            ));
            assert!(view.cell.is_none());
        });
    };
    cx.simulate_mouse_down(header, MouseButton::Left, Modifiers::default());
    cx.simulate_mouse_up(header, MouseButton::Left, Modifiers::default());
    settle(&mut cx);
    assert_open(&cx, "Field 0");
    cx.simulate_keystrokes("escape enter");
    settle(&mut cx);
    assert_open(&cx, "Field 0");
    cx.simulate_keystrokes("escape");
    settle(&mut cx);
    cx.simulate_mouse_down(header, MouseButton::Right, Modifiers::default());
    cx.simulate_mouse_up(header, MouseButton::Right, Modifiers::default());
    settle(&mut cx);
    assert_open(&cx, "Field 0");
    cx.simulate_keystrokes("escape tab enter");
    settle(&mut cx);
    assert_open(&cx, "Field 1");
}

#[gpui::test]
fn narrow_tables_keep_readable_columns_and_scroll_to_the_last_one(cx: &mut TestAppContext) {
    let (_directory, view, mut cx) = open(cx, 11, 600.);
    // Fitted to their content, never below the minimum.
    let heading = cx.debug_bounds("table-heading-0").unwrap().size.width;
    assert!(heading >= px(table::MIN_COLUMN_WIDTH));
    let first = cx.debug_bounds("table-cell-1-Field 0").unwrap();
    let second = cx.debug_bounds("table-cell-1-Field 1").unwrap();
    assert_eq!(second.left() - first.left(), heading);
    let (horizontal, vertical) = view.read_with(&cx, |view, _| {
        (
            view.horizontal.clone(),
            bezel::ui::scroll::Scroller::from(&view.list),
        )
    });
    assert!(horizontal.max_offset().x > px(0.));
    assert!(vertical.max_offset().y > px(0.));
    let viewport = cx.debug_bounds("table-body").unwrap();
    cx.simulate_event(ScrollEvent {
        position: viewport.center(),
        delta: ScrollDelta::Pixels(point(px(-5000.), px(0.))),
        modifiers: Modifiers::default(),
        touch_phase: gpui::TouchPhase::Moved,
        source: ScrollSource::Pointer,
    });
    settle(&mut cx);
    assert!(horizontal.offset().x < px(0.));
    // The sheet's columns run to Z, past the table's own.
    let last = cx.debug_bounds("table-letter-25").unwrap();
    assert!(last.right() <= viewport.right());
    assert!(last.left() >= viewport.left());
    let last = cx.debug_bounds("table-heading-10").unwrap();
    let cell = cx.debug_bounds("table-cell-5-Field 10").unwrap();
    cx.simulate_event(ScrollEvent {
        position: viewport.center(),
        delta: ScrollDelta::Pixels(point(px(0.), px(-80.))),
        modifiers: Modifiers::default(),
        touch_phase: gpui::TouchPhase::Moved,
        source: ScrollSource::Pointer,
    });
    settle(&mut cx);
    assert!(vertical.offset().y < px(0.));
    assert_eq!(cx.debug_bounds("table-heading-10").unwrap(), last);
    let moved = cx.debug_bounds("table-cell-5-Field 10").unwrap();
    assert_eq!(moved.left(), cell.left());
    assert!(moved.top() < cell.top());
}

#[gpui::test]
fn dragging_a_letters_edge_resizes_its_column_without_starting_an_edit(cx: &mut TestAppContext) {
    let (_directory, view, mut cx) = open(cx, 3, 700.);
    let width = cx.debug_bounds("table-heading-0").unwrap().size.width;
    let next = cx.debug_bounds("table-heading-1").unwrap().size.width;
    let grip = cx.debug_bounds("table-resize-0").unwrap().center();
    cx.simulate_mouse_down(grip, MouseButton::Left, Modifiers::default());
    assert!(
        view.read_with(&cx, |view, _| view.resizing.is_some()),
        "the grip takes the press"
    );
    cx.simulate_mouse_move(
        grip + point(px(10.), px(0.)),
        Some(MouseButton::Left),
        Modifiers::default(),
    );
    assert!(
        cx.update(|_, cx| cx.has_active_drag()),
        "the grip starts a column drag"
    );
    cx.simulate_mouse_move(
        grip + point(px(120.), px(0.)),
        Some(MouseButton::Left),
        Modifiers::default(),
    );
    cx.simulate_mouse_up(
        grip + point(px(120.), px(0.)),
        MouseButton::Left,
        Modifiers::default(),
    );
    settle(&mut cx);
    assert_eq!(
        cx.debug_bounds("table-heading-0").unwrap().size.width,
        width + px(120.)
    );
    assert_eq!(cx.debug_bounds("table-heading-1").unwrap().size.width, next);
    let first = cx.debug_bounds("table-cell-1-Field 0").unwrap();
    let second = cx.debug_bounds("table-cell-1-Field 1").unwrap();
    assert_eq!(second.left() - first.left(), width + px(120.));
    assert!(view.read_with(&cx, |view, _| view.cell.is_none()));
    let grip = cx.debug_bounds("table-resize-0").unwrap().center();
    let end = point(px(60.), grip.y);
    cx.simulate_mouse_down(grip, MouseButton::Left, Modifiers::default());
    cx.simulate_mouse_move(
        grip - point(px(10.), px(0.)),
        Some(MouseButton::Left),
        Modifiers::default(),
    );
    cx.simulate_mouse_move(end, Some(MouseButton::Left), Modifiers::default());
    cx.simulate_mouse_up(end, MouseButton::Left, Modifiers::default());
    settle(&mut cx);
    assert_eq!(
        cx.debug_bounds("table-heading-0").unwrap().size.width,
        px(table::MIN_COLUMN_WIDTH)
    );
    let grip = cx.debug_bounds("table-resize-0").unwrap().center();
    cx.simulate_click(grip, Modifiers::default());
    cx.simulate_event(gpui::MouseDownEvent {
        position: grip,
        button: MouseButton::Left,
        modifiers: Modifiers::default(),
        click_count: 2,
        first_mouse: false,
    });
    cx.simulate_event(gpui::MouseUpEvent {
        position: grip,
        button: MouseButton::Left,
        modifiers: Modifiers::default(),
        click_count: 2,
    });
    settle(&mut cx);
    let fitted = cx.debug_bounds("table-heading-0").unwrap().size.width;
    assert!(
        fitted > px(table::MIN_COLUMN_WIDTH),
        "a double press fits it"
    );
    cx.simulate_resize(size(px(500.), px(400.)));
    settle(&mut cx);
    assert_eq!(
        cx.debug_bounds("table-heading-0").unwrap().size.width,
        fitted,
        "the fitted width is kept"
    );
    cx.update(|_, cx| {
        view.update(cx, |view, cx| {
            view.cell = Some(Cell::Head("Field 0".into()));
            view.cell_field
                .update(cx, |field, cx| field.set_content("Renamed", cx));
            view.commit_cell(cx);
        })
    });
    cx.simulate_resize(size(px(600.), px(400.)));
    settle(&mut cx);
    assert_eq!(
        cx.debug_bounds("table-heading-0").unwrap().size.width,
        fitted
    );
}

#[gpui::test]
fn dragging_a_column_persists_order_and_keeps_its_cells_together(cx: &mut TestAppContext) {
    let (directory, _, mut cx) = open(cx, 3, 700.);
    let first = cx.debug_bounds("table-letter-0").unwrap().center();
    let last = cx.debug_bounds("table-letter-2").unwrap();
    let end = point(last.right() - px(20.), first.y);
    cx.simulate_mouse_down(first, MouseButton::Left, Modifiers::default());
    cx.simulate_mouse_move(
        first + point(px(12.), px(0.)),
        Some(MouseButton::Left),
        Modifiers::default(),
    );
    assert!(cx.update(|_, cx| cx.has_active_drag()));
    settle(&mut cx);
    cx.simulate_mouse_move(end, Some(MouseButton::Left), Modifiers::default());
    settle(&mut cx);
    cx.simulate_mouse_up(end, MouseButton::Left, Modifiers::default());
    settle(&mut cx);
    let table = directory.stories(&mut cx);
    assert_eq!(table.column_layout.order(&table.columns), [1, 2, 0]);
    let moved = cx.debug_bounds("table-cell-1-Field 0").unwrap();
    let left = cx.debug_bounds("table-cell-1-Field 2").unwrap();
    assert!(moved.left() > left.left());
}

#[gpui::test]
fn dragging_a_row_persists_manual_order_and_sort_clears_back_to_it(cx: &mut TestAppContext) {
    let (directory, view, mut cx) = open(cx, 2, 700.);
    // A row's number is its handle.
    let third = cx.debug_bounds("table-row-number-3").unwrap().center();
    let first = cx.debug_bounds("table-row-number-1").unwrap().center();
    let end = third + point(px(0.), px(5.));
    cx.simulate_mouse_down(first, MouseButton::Left, Modifiers::default());
    cx.simulate_mouse_move(
        first + point(px(0.), px(10.)),
        Some(MouseButton::Left),
        Modifiers::default(),
    );
    assert!(cx.update(|_, cx| cx.has_active_drag()));
    settle(&mut cx);
    cx.simulate_mouse_move(end, Some(MouseButton::Left), Modifiers::default());
    settle(&mut cx);
    cx.simulate_mouse_up(end, MouseButton::Left, Modifiers::default());
    settle(&mut cx);

    let page = directory.read(&mut cx, 3);
    assert_eq!(
        page.rows.iter().map(|row| row.rowid).collect::<Vec<_>>(),
        [2, 3, 1]
    );
    let sorted = |cx: &mut VisualTestContext, sort: Option<protocol::table::Sort>| {
        cx.update(|_, cx| view.update(cx, |view, cx| view.sort_rows(sort, cx)));
        settle(cx);
        cx.update(|_, cx| view.read(cx).page(cx).unwrap().rows[0].rowid)
    };
    let by_field = protocol::table::Sort {
        column: "Field 0".into(),
        descending: false,
    };
    assert_eq!(sorted(&mut cx, Some(by_field)), 1);
    assert_eq!(sorted(&mut cx, None), 2);
}

#[gpui::test]
fn select_options_are_shared_and_rename_existing_choices(cx: &mut TestAppContext) {
    let (directory, view, mut cx) = open(cx, 1, 600.);
    directory.write(r#"UPDATE stories SET "Field 0" = 'Open' WHERE rowid IN (1, 2)"#);
    directory
        .run(&mut cx, |runtime, project| {
            runtime.tables().write_column(
                project,
                STORIES.into(),
                "Field 0".into(),
                Some(ColType::Select),
                None,
            )
        })
        .unwrap();
    let record = directory.stories(&mut cx);
    cx.update(|window, cx| {
        view.update(cx, |view, cx| {
            view.source
                .update(cx, |source, cx| source.adopt(record, cx));
            view.start_edit(
                Cell::Option {
                    column: "Field 0".into(),
                    previous: Some("Open".into()),
                },
                window,
                cx,
            );
            view.cell_field
                .update(cx, |field, cx| field.set_content("Ready", cx));
            view.commit_cell(cx);
            view.start_edit(
                Cell::Option {
                    column: "Field 0".into(),
                    previous: None,
                },
                window,
                cx,
            );
            view.cell_field
                .update(cx, |field, cx| field.set_content("Done", cx));
            view.commit_cell(cx);
        });
    });
    settle(&mut cx);
    let cell = cx.debug_bounds("table-cell-1-Field 0").unwrap().center();
    cx.simulate_mouse_down(cell, MouseButton::Left, Modifiers::default());
    cx.simulate_mouse_up(cell, MouseButton::Left, Modifiers::default());
    settle(&mut cx);
    cx.update(|_, cx| {
        view.update(cx, |view, cx| {
            assert!(view.choosing.get().is_some_and(|open| open.rowid == 1));
            let revision = view.page(cx).unwrap().revision;
            view.choose_option(1, "Field 0", "Done", revision, cx);
        });
    });
    settle(&mut cx);
    cx.update(|_, cx| {
        view.update(cx, |view, cx| {
            let revision = view.page(cx).unwrap().revision;
            view.choose_option(3, "Field 0", "", revision, cx);
        });
    });
    let table = directory.stories(&mut cx);
    assert_eq!(
        table.column_layout.settings["Field 0"].select_options,
        ["Ready", "Done"]
    );
    let page = directory.read(&mut cx, 3);
    assert_eq!(page.rows[0].cells[0], "Done");
    assert_eq!(page.rows[1].cells[0], "Ready");
    assert!(page.rows[2].cells[0].is_null());
}

#[gpui::test]
fn the_grid_selects_a_rectangle_and_pastes_and_undoes_atomically(cx: &mut TestAppContext) {
    let (directory, view, mut cx) = open(cx, 3, 600.);
    directory
        .run(&mut cx, |runtime, project| {
            runtime.tables().write_column(
                project,
                STORIES.into(),
                "Field 1".into(),
                Some(ColType::Number),
                None,
            )
        })
        .unwrap();
    let record = directory.stories(&mut cx);
    cx.update(|_, cx| {
        let source = view.read(cx).source.clone();
        source.update(cx, |source, cx| source.adopt(record, cx));
    });
    settle(&mut cx);
    let cell = cx.debug_bounds("table-cell-1-Field 0").unwrap().center();
    cx.simulate_mouse_down(cell, MouseButton::Left, Modifiers::default());
    cx.simulate_mouse_up(cell, MouseButton::Left, Modifiers::default());
    settle(&mut cx);
    cx.update(|_, cx| {
        cx.write_to_clipboard(ClipboardItem::new_string("alpha\t3\nbeta\tbad".into()))
    });
    cx.simulate_keystrokes("cmd-v");
    settle(&mut cx);
    assert!(view.read_with(&cx, |view, _| view.clipboard.error.is_some()));
    let page = directory.read(&mut cx, 2);
    assert!(
        page.rows
            .iter()
            .all(|row| row.cells[0].is_null() && row.cells[1].is_null())
    );

    cx.update(|_, cx| {
        cx.write_to_clipboard(ClipboardItem::new_string("\"a\tb\"\t3\nbeta\t2".into()))
    });
    cx.simulate_keystrokes("cmd-v");
    settle(&mut cx);
    cx.simulate_keystrokes("shift-right shift-down cmd-c");
    settle(&mut cx);
    assert_eq!(
        cx.update(|_, cx| cx.read_from_clipboard().and_then(|item| item.text()))
            .as_deref(),
        Some("\"a\tb\"\t3\nbeta\t2\n")
    );
    let page = directory.read(&mut cx, 2);
    assert_eq!(
        page.rows[0].cells[..2],
        [serde_json::json!("a\tb"), serde_json::json!(3)]
    );
    assert_eq!(
        page.rows[1].cells[..2],
        [serde_json::json!("beta"), serde_json::json!(2)]
    );
    cx.simulate_keystrokes("cmd-z");
    settle(&mut cx);
    let page = directory.read(&mut cx, 2);
    assert!(
        page.rows
            .iter()
            .all(|row| row.cells[0].is_null() && row.cells[1].is_null())
    );
    cx.simulate_keystrokes("left up");
    cx.update(|_, cx| {
        cx.write_to_clipboard(ClipboardItem::new_string("north\r\n\r\nsouth".into()))
    });
    cx.simulate_keystrokes("cmd-v");
    settle(&mut cx);
    let page = directory.read(&mut cx, 3);
    assert_eq!(page.rows[0].cells[0], "north");
    assert!(page.rows[1].cells[0].is_null());
    assert_eq!(page.rows[2].cells[0], "south");
}

#[gpui::test]
fn moving_the_grid_selection_reveals_cells_and_drag_can_extend_it(cx: &mut TestAppContext) {
    let (_directory, view, mut cx) = open(cx, 9, 400.);
    let first = cx.debug_bounds("table-cell-1-Field 0").unwrap().center();
    let second = cx.debug_bounds("table-cell-2-Field 1").unwrap().center();
    cx.simulate_mouse_down(first, MouseButton::Left, Modifiers::default());
    cx.simulate_mouse_move(
        first + point(px(10.), px(0.)),
        Some(MouseButton::Left),
        Modifiers::default(),
    );
    settle(&mut cx);
    cx.simulate_mouse_move(second, Some(MouseButton::Left), Modifiers::default());
    cx.simulate_mouse_up(second, MouseButton::Left, Modifiers::default());
    settle(&mut cx);
    view.read_with(&cx, |view, _| {
        let range = view.grid.range.as_ref().unwrap();
        assert_eq!((range.anchor.rowid, range.active.rowid), (1, 2));
        assert_eq!(range.active.column, "Field 1");
    });
    cx.simulate_keystrokes(
        "tab right right right down down down down down down down down down down down",
    );
    settle(&mut cx);
    view.read_with(&cx, |view, _| {
        assert_eq!(view.grid.range.as_ref().unwrap().active.column, "Field 5");
        assert!(view.horizontal.offset().x < px(0.));
        assert!(bezel::ui::scroll::Scroller::from(&view.list).offset().y < px(0.));
    });
}

#[gpui::test]
fn column_formats_persist_and_preserve_cell_values(cx: &mut TestAppContext) {
    let (directory, view, mut cx) = open(cx, 3, 500.);
    for (column, kind) in [("Field 1", ColType::Number), ("Field 2", ColType::Date)] {
        directory
            .run(&mut cx, |runtime, project| {
                runtime.tables().write_column(
                    project,
                    STORIES.into(),
                    column.into(),
                    Some(kind),
                    None,
                )
            })
            .unwrap();
    }
    directory.write(&format!(
        "UPDATE stories SET \"Field 0\" = '{}', \"Field 1\" = 12.345, \"Field 2\" = 0 WHERE rowid = 1",
        "words that should wrap ".repeat(12),
    ));
    let record = directory.stories(&mut cx);
    cx.update(|_, cx| {
        view.update(cx, |view, cx| {
            view.source
                .update(cx, |source, cx| source.adopt(record, cx));
        });
    });
    settle(&mut cx);
    let short = cx.debug_bounds("table-cell-1-Field 0").unwrap();
    cx.update(|_, cx| {
        view.update(cx, |view, cx| {
            view.set_column_format("Field 0", table::ColumnFormat::Wrap(true), cx);
            view.set_column_format("Field 1", table::ColumnFormat::DecimalPlaces(Some(2)), cx);
            view.set_column_format(
                "Field 2",
                table::ColumnFormat::Date(Some(table::DateFormat::Iso)),
                cx,
            );
        });
    });
    settle(&mut cx);
    assert!(cx.debug_bounds("table-cell-1-Field 0").unwrap().size.height > short.size.height);
    let table = directory.stories(&mut cx);
    let page = directory.read(&mut cx, 1);
    assert_eq!(page.rows[0].cells[1], serde_json::json!(12.345));
    assert_eq!(
        super::display_text(
            &page.rows[0].cells[1],
            ColType::Number,
            table.column_layout.settings.get("Field 1")
        ),
        "12.35"
    );
    assert_eq!(page.rows[0].cells[2], serde_json::json!(0));
    assert_eq!(
        super::display_text(
            &page.rows[0].cells[2],
            ColType::Date,
            table.column_layout.settings.get("Field 2")
        ),
        "1970-01-01"
    );
}

#[gpui::test]
fn table_sort_orders_every_row_read_and_can_be_cleared(cx: &mut TestAppContext) {
    let (directory, view, mut cx) = open(cx, 1, 650.);
    directory
        .run(&mut cx, |runtime, project| {
            runtime.tables().add_rows(project, STORIES.into(), 182)
        })
        .unwrap();
    directory.write(r#"UPDATE stories SET "Field 0" = 'a' WHERE rowid IN (201, 202); UPDATE stories SET "Field 0" = 'z' WHERE rowid = 1"#);
    let act = |cx: &mut VisualTestContext,
               act: &dyn Fn(&mut TableView, &mut gpui::Context<TableView>)| {
        cx.update(|_, cx| view.update(cx, act));
        settle(cx);
    };
    let rows = |cx: &mut VisualTestContext| {
        cx.update(|_, cx| {
            let page = view.read(cx).page(cx).unwrap();
            page.rows.iter().map(|row| row.rowid).collect::<Vec<_>>()
        })
    };
    let sort = |descending| {
        Some(protocol::table::Sort {
            column: "Field 0".into(),
            descending,
        })
    };
    let record = directory.stories(&mut cx);
    act(&mut cx, &|view, cx| {
        view.source
            .update(cx, |source, cx| source.adopt(record.clone(), cx));
    });
    act(&mut cx, &|view, cx| view.sort_rows(sort(false), cx));
    assert_eq!(rows(&mut cx)[..3], [201, 202, 1]);
    act(&mut cx, &|view, cx| view.sort_rows(sort(true), cx));
    assert_eq!(rows(&mut cx)[0], 1);
    act(&mut cx, &|view, cx| {
        view.source.update(cx, |source, cx| source.more(cx))
    });
    assert_eq!(rows(&mut cx)[200], 199);
    act(&mut cx, &|view, cx| view.sort_rows(None, cx));
    assert_eq!(rows(&mut cx)[1], 2);
}

#[gpui::test]
fn table_previews_scroll_instead_of_compressing_columns(cx: &mut TestAppContext) {
    let (_directory, view, mut visual) = open(cx, 11, 600.);
    let source = view.read_with(&visual, |view, _| view.source.clone());
    let preview = visual.add_window(|_, cx| {
        cx.observe(&source, |_, _, cx| cx.notify()).detach();
        TablePreview {
            source,
            sizing: Sizing::default(),
            scroll: gpui::ScrollHandle::new(),
        }
    });
    let view = preview.root(&mut visual).unwrap();
    let mut visual = VisualTestContext::from_window(preview.into(), &visual);
    visual.simulate_resize(size(px(500.), px(300.)));
    settle(&mut visual);
    view.read_with(&visual, |view, _| {
        assert!(view.scroll.max_offset().x > px(0.));
        assert!(view.scroll.max_offset().y > px(0.));
    });
}

#[gpui::test]
fn a_reloaded_table_does_not_apply_a_draft_to_a_replacement_row(cx: &mut TestAppContext) {
    let (directory, view, mut cx) = open(cx, 1, 600.);
    cx.update(|window, cx| {
        view.update(cx, |view, cx| {
            view.start_edit(
                Cell::Value {
                    rowid: 1,
                    column: "Field 0".into(),
                },
                window,
                cx,
            );
            view.cell_field
                .update(cx, |field, cx| field.set_content("Draft", cx));
        })
    });
    directory.write(r#"DELETE FROM stories; INSERT INTO stories("Field 0") VALUES('Replacement')"#);
    let record = directory.stories(&mut cx);
    cx.update(|_, cx| {
        view.update(cx, |view, cx| {
            view.source
                .update(cx, |source, cx| source.adopt(record, cx));
            view.commit_cell(cx);
        })
    });
    settle(&mut cx);
    cx.update(|_, cx| {
        let view = view.read(cx);
        assert!(view.cell.is_some());
        assert_eq!(view.cell_field.read(cx).content(), "Draft");
        assert!(view.source.read(cx).error.is_some());
    });
    assert_eq!(directory.read(&mut cx, 10).rows[0].cells[0], "Replacement");
}

#[gpui::test]
fn table_rows_are_read_further_on_asking_and_a_new_row_opens_at_the_end(cx: &mut TestAppContext) {
    let (directory, view, mut cx) = open(cx, 2, 800.);
    directory
        .run(&mut cx, |runtime, project| {
            runtime.tables().add_rows(project, STORIES.into(), 405)
        })
        .unwrap();
    let record = directory.stories(&mut cx);
    cx.update(|_, cx| {
        view.update(cx, |view, cx| {
            view.source
                .update(cx, |source, cx| source.adopt(record, cx));
        })
    });
    settle(&mut cx);
    let held = |cx: &mut VisualTestContext| {
        view.read_with(cx, |view, cx| {
            let page = view.page(cx).unwrap();
            (page.rows.len(), page.total)
        })
    };
    assert_eq!(held(&mut cx), (200, 425));
    cx.update(|_, cx| view.update(cx, |view, cx| view.source.update(cx, |t, cx| t.more(cx))));
    settle(&mut cx);
    assert_eq!(held(&mut cx), (400, 425));
    view.read_with(&cx, |view, cx| {
        let page = view.page(cx).unwrap();
        assert_eq!(page.rows[0].rowid, 1);
        assert_eq!(page.rows[200].rowid, 201);
    });
    cx.update(|window, cx| view.update(cx, |view, cx| view.add_row("Field 0".into(), window, cx)));
    settle(&mut cx);
    view.read_with(&cx, |view, cx| {
        let page = view.page(cx).unwrap();
        assert_eq!(page.total, 426);
        assert!(page.rows.iter().any(|row| row.rowid == 426));
        assert_eq!(
            view.cell,
            Some(Cell::Value {
                rowid: 426,
                column: "Field 0".into()
            })
        );
    });
    cx.update(|_, cx| view.update(cx, |view, cx| view.drop_cell(cx)));
    directory
        .run(&mut cx, |runtime, project| {
            runtime
                .tables()
                .delete_rows(project, STORIES.into(), (201..=426).collect())
        })
        .unwrap();
    let record = directory.stories(&mut cx);
    cx.update(|_, cx| {
        view.update(cx, |view, cx| {
            view.source
                .update(cx, |source, cx| source.adopt(record, cx));
        })
    });
    settle(&mut cx);
    assert_eq!(held(&mut cx), (200, 200));
}

#[gpui::test]
fn unchanged_cells_preserve_spaces_empty_strings_nulls_and_storage_types(cx: &mut TestAppContext) {
    let (directory, view, mut cx) = open(cx, 1, 600.);
    directory
        .run(&mut cx, |runtime, project| {
            runtime.tables().write_column(
                project,
                STORIES.into(),
                "Field 0".into(),
                Some(ColType::Number),
                None,
            )
        })
        .unwrap();
    let connection =
        rusqlite::Connection::open(directory.0.path().join(".cydonia/data.db")).unwrap();
    connection.execute_batch(r#"DELETE FROM stories; INSERT INTO stories("Field 0") VALUES('  keep  '), (''), (NULL), (44); CREATE TRIGGER reject_unchanged BEFORE UPDATE ON stories BEGIN SELECT RAISE(ABORT, 'unchanged cells must not write'); END;"#).unwrap();
    let record = directory.stories(&mut cx);
    cx.update(|_, cx| {
        view.update(cx, |view, cx| {
            view.source
                .update(cx, |source, cx| source.adopt(record, cx));
        })
    });
    settle(&mut cx);
    for id in 1..=4 {
        cx.update(|window, cx| {
            view.update(cx, |view, cx| {
                view.start_edit(
                    Cell::Value {
                        rowid: id,
                        column: "Field 0".into(),
                    },
                    window,
                    cx,
                );
                view.commit_cell(cx);
                assert!(view.cell.is_none());
            })
        });
    }
    let rows = directory.read(&mut cx, 10).rows;
    assert_eq!(rows[0].cells[0], "  keep  ");
    assert_eq!(rows[1].cells[0], "");
    assert!(rows[2].cells[0].is_null());
    assert_eq!(rows[3].cells[0], 44);
    connection
        .execute_batch("DROP TRIGGER reject_unchanged")
        .unwrap();
    let record = directory.stories(&mut cx);
    cx.update(|_, cx| {
        view.update(cx, |view, cx| {
            view.source
                .update(cx, |source, cx| source.adopt(record, cx));
        })
    });
    settle(&mut cx);
    cx.update(|window, cx| {
        view.update(cx, |view, cx| {
            view.start_edit(
                Cell::Value {
                    rowid: 1,
                    column: "Field 0".into(),
                },
                window,
                cx,
            );
            view.cell_field
                .update(cx, |field, cx| field.set_content("  12  ", cx));
            view.commit_cell(cx);
            view.start_edit(
                Cell::Value {
                    rowid: 2,
                    column: "Field 0".into(),
                },
                window,
                cx,
            );
            view.cell_field
                .update(cx, |field, cx| field.set_content("13", cx));
            view.commit_cell(cx);
        })
    });
    settle(&mut cx);
    let rows = directory.read(&mut cx, 10).rows;
    assert_eq!(rows[0].cells[0], 12);
    assert_eq!(rows[1].cells[0], 13);
}

#[gpui::test]
fn shift_extends_whole_rows_and_columns(cx: &mut TestAppContext) {
    let (directory, view, mut cx) = open(cx, 2, 700.);
    directory.write(r#"UPDATE stories SET "Field 0" = 'a' || rowid, "Field 1" = 'b' || rowid"#);
    let record = directory.stories(&mut cx);
    cx.update(|_, cx| {
        let source = view.read(cx).source.clone();
        source.update(cx, |source, cx| source.adopt(record, cx));
    });
    settle(&mut cx);
    let copied = |cx: &mut VisualTestContext| {
        cx.simulate_keystrokes("cmd-c");
        settle(cx);
        cx.update(|_, cx| cx.read_from_clipboard().and_then(|item| item.text()))
            .unwrap()
    };
    let press = |cx: &mut VisualTestContext, at: &'static str, modifiers: Modifiers| {
        let at = cx.debug_bounds(at).unwrap().center();
        cx.simulate_click(at, modifiers);
        settle(cx);
    };
    press(&mut cx, "table-row-number-1", Modifiers::default());
    press(&mut cx, "table-row-number-3", Modifiers::shift());
    assert_eq!(copied(&mut cx), "a1\tb1\na2\tb2\na3\tb3\n");
    cx.simulate_keystrokes("shift-down");
    assert_eq!(copied(&mut cx), "a1\tb1\na2\tb2\na3\tb3\na4\tb4\n");

    cx.simulate_keystrokes("ctrl-space");
    cx.simulate_keystrokes("shift-right");
    let rows: Vec<String> = (1..=20).map(|row| format!("a{row}\tb{row}\n")).collect();
    assert_eq!(copied(&mut cx), rows.concat());

    press(&mut cx, "table-letter-1", Modifiers::default());
    press(&mut cx, "table-letter-0", Modifiers::shift());
    assert_eq!(copied(&mut cx), rows.concat());
    press(&mut cx, "table-cell-2-Field 1", Modifiers::default());
    cx.simulate_keystrokes("shift-space");
    assert_eq!(copied(&mut cx), "a2\tb2\n");
}

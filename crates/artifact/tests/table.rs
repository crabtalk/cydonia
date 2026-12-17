use cydonia_artifact::{
    table::{ColType, Column, Home, rows::Edit, store::Data},
    testing::Scratch,
};

#[test]
fn manual_order_survives_schema_changes_and_does_not_follow_reused_row_ids() {
    let scratch = Scratch::new("row-order");
    let path = scratch.path().to_path_buf();
    let mut data = Data::open(&Home::App(path.clone())).unwrap();
    let column = Column {
        name: "Name".into(),
        kind: ColType::Text,
    };
    let key = data.create("Tasks", None, &[column], None).unwrap().key;
    let ids = data.add_rows(&key, 3).unwrap();
    let revision = data.read(&key, None, false, 3, 0).unwrap().revision;
    data.move_row(&key, ids[2], None, Some(ids[0]), revision)
        .unwrap();
    let key = data.update(&key, None, Some("Moved")).unwrap().key;
    data.write_column(&key, "rowid", Some(ColType::Text), None)
        .unwrap();
    data.write_column(&key, "Name", Some(ColType::Number), None)
        .unwrap();
    let order = |data: &Data| {
        data.read(&key, None, false, 3, 0)
            .unwrap()
            .rows
            .into_iter()
            .map(|row| row.rowid)
            .collect::<Vec<_>>()
    };
    assert_eq!(order(&data), [ids[2], ids[0], ids[1]]);
    let first = data.read(&key, None, false, 1, 0).unwrap();
    let after = first.continuation().unwrap();
    let more = data
        .read_more(&key, None, false, 2, after)
        .unwrap()
        .unwrap();
    assert_eq!(
        more.iter().map(|row| row.rowid).collect::<Vec<_>>(),
        ids[..2]
    );
    data.write("DELETE FROM moved WHERE _rowid_ = 3; INSERT INTO moved DEFAULT VALUES")
        .unwrap();
    assert!(
        data.read_more(&key, None, false, 2, after)
            .unwrap()
            .is_none()
    );
    assert_eq!(order(&data), ids);
}

#[test]
fn a_table_page_continues_in_the_same_order_and_revision() {
    let scratch = Scratch::new("continue-table-page");
    let home = Home::App(scratch.path().to_path_buf());
    let mut data = Data::open(&home).unwrap();
    let columns = [Column {
        name: "Name".into(),
        kind: ColType::Text,
    }];
    let key = data.create("Tasks", None, &columns, None).unwrap().key;
    data.write("INSERT INTO tasks (rowid, Name) VALUES (2, 'A'), (5, 'B'), (8, ''), (13, 'A')")
        .unwrap();
    for (sort, descending, ordered) in [
        (None, false, [2, 5, 8, 13]),
        (Some("Name"), false, [2, 13, 5, 8]),
        (Some("Name"), true, [5, 2, 13, 8]),
    ] {
        let page = data.read(&key, sort, descending, 2, 0).unwrap();
        let more = data
            .read_more(&key, sort, descending, 2, page.continuation().unwrap())
            .unwrap()
            .unwrap();
        assert_eq!(
            page.rows
                .iter()
                .chain(&more)
                .map(|row| row.rowid)
                .collect::<Vec<_>>(),
            ordered
        );
    }

    let page = data.read(&key, None, false, 2, 0).unwrap();
    let mut other = Data::open(&home).unwrap();
    other.write("DELETE FROM tasks WHERE rowid = 2").unwrap();
    assert!(
        data.read_more(&key, None, false, 2, page.continuation().unwrap())
            .unwrap()
            .is_none()
    );
}

#[test]
fn an_external_table_can_be_archived_without_metadata() {
    let scratch = Scratch::new("external-table");
    let path = scratch.path().to_path_buf();
    let mut data = Data::open(&Home::App(path.clone())).unwrap();
    let connection = rusqlite::Connection::open(path.join("data.db")).unwrap();
    connection
        .execute_batch("CREATE TABLE external (name TEXT)")
        .unwrap();
    data.archive("external", true).unwrap();
    assert!(data.list().unwrap()[0].archived);
    data.archive("external", false).unwrap();
    assert!(!data.list().unwrap()[0].archived);
    assert!(data.archive("missing", true).is_err());
}

#[test]
fn writing_a_missing_row_rejects_the_whole_batch() {
    let scratch = Scratch::new("missing-row");
    let path = scratch.path().to_path_buf();
    let mut data = Data::open(&Home::App(path.clone())).unwrap();
    let key = data
        .create(
            "Tasks",
            None,
            &[Column {
                name: "Name".into(),
                kind: ColType::Text,
            }],
            None,
        )
        .unwrap()
        .key;
    let rowid = data.add_rows(&key, 1).unwrap()[0];
    assert!(
        data.write_cells(
            &key,
            &[
                Edit {
                    rowid,
                    column: "Name".into(),
                    value: "Changed".into()
                },
                Edit {
                    rowid: rowid + 1,
                    column: "Name".into(),
                    value: "Gone".into()
                },
            ]
        )
        .is_err()
    );
    assert!(data.read(&key, None, false, 10, 0).unwrap().rows[0].cells[0].is_null());
}

#[test]
fn retyping_preserves_tables_with_the_scratch_name() {
    let path_scratch = Scratch::new("rebuild");
    let path = path_scratch.path().to_path_buf();
    let mut data = Data::open(&Home::App(path.clone())).unwrap();
    let columns = [Column {
        name: "Name".into(),
        kind: ColType::Text,
    }];
    let key = data.create("Tasks", None, &columns, None).unwrap().key;
    let other = data
        .create("Tasks rebuilding", None, &columns, None)
        .unwrap()
        .key;
    let ids = data.add_rows(&other, 1).unwrap();
    data.write_cells(
        &other,
        &[Edit {
            rowid: ids[0],
            column: "Name".into(),
            value: "Keep".into(),
        }],
    )
    .unwrap();
    data.write_column(&key, "Name", Some(ColType::Number), None)
        .unwrap();
    assert_eq!(
        data.read(&other, None, false, 10, 0).unwrap().rows[0].cells[0],
        "Keep"
    );
    assert_eq!(data.list().unwrap().len(), 2);
}

#[test]
fn retyping_preserves_external_schema_and_rolls_back_failures() {
    let scratch = Scratch::new("schema");
    let path = scratch.path().to_path_buf();
    let mut data = Data::open(&Home::App(path.clone())).unwrap();
    let connection = rusqlite::Connection::open(path.join("data.db")).unwrap();
    connection.execute_batch("CREATE TABLE external (name TEXT NOT NULL UNIQUE DEFAULT 'kept', amount TEXT CHECK(amount <> 'bad'), calculated TEXT GENERATED ALWAYS AS (name || amount) VIRTUAL); CREATE INDEX external_amount ON external(amount); CREATE TABLE audit(value TEXT); CREATE TRIGGER external_changed AFTER UPDATE ON external BEGIN INSERT INTO audit VALUES(new.name); END; INSERT INTO external(name, amount) VALUES('first', '12')").unwrap();
    data.write_column("external", "amount", Some(ColType::Number), None)
        .unwrap();
    assert_eq!(connection.query_row("SELECT count(*) FROM sqlite_schema WHERE name IN ('external_amount', 'external_changed')", [], |r| r.get::<_, i64>(0)).unwrap(), 2);
    let rowid = data.add_rows("external", 1).unwrap()[0];
    assert_eq!(
        connection
            .query_row("SELECT name FROM external WHERE rowid = ?1", [rowid], |r| r
                .get::<_, String>(0))
            .unwrap(),
        "kept"
    );
    assert!(
        connection
            .execute("INSERT INTO external(name) VALUES(NULL)", [])
            .is_err()
    );
    assert!(
        connection
            .execute("INSERT INTO external(name) VALUES('kept')", [])
            .is_err()
    );
    connection
        .execute(
            "UPDATE external SET name = 'changed' WHERE rowid = ?1",
            [rowid],
        )
        .unwrap();
    assert_eq!(
        connection
            .query_row("SELECT value FROM audit", [], |r| r.get::<_, String>(0))
            .unwrap(),
        "changed"
    );
    let before: String = connection
        .query_row(
            "SELECT sql FROM sqlite_schema WHERE name = 'external'",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert!(
        data.write_column("external", "amount", Some(ColType::Text), Some("name"))
            .is_err()
    );
    let after: String = connection
        .query_row(
            "SELECT sql FROM sqlite_schema WHERE name = 'external'",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(before, after);
    assert_eq!(
        data.read("external", None, false, 10, 0)
            .unwrap()
            .rows
            .len(),
        2
    );
}

#[test]
fn failed_retyping_preserves_schema_data_and_column_name() {
    let scratch = Scratch::new("schema-rollback");
    let path = scratch.path().to_path_buf();
    let mut data = Data::open(&Home::App(path.clone())).unwrap();
    let connection = rusqlite::Connection::open(path.join("data.db")).unwrap();
    connection.execute_batch("CREATE TABLE external (name TEXT UNIQUE); INSERT INTO external VALUES('01'), ('1'); CREATE INDEX external_name ON external(name)").unwrap();
    assert!(
        data.write_column("external", "name", Some(ColType::Number), Some("Renamed"))
            .is_err()
    );
    let page = data.read("external", None, false, 10, 0).unwrap();
    assert_eq!(page.columns[0].name, "name");
    assert_eq!(page.rows[0].cells[0], "01");
    assert_eq!(page.rows[1].cells[0], "1");
    assert_eq!(
        connection
            .query_row(
                "SELECT count(*) FROM sqlite_schema WHERE name = 'external_name'",
                [],
                |r| r.get::<_, i64>(0)
            )
            .unwrap(),
        1
    );
}

#[test]
fn checked_edits_reject_reused_ids_after_raw_writes_and_reopening() {
    let scratch = Scratch::new("row-conflict");
    let path = scratch.path().to_path_buf();
    let home = Home::App(path.clone());
    let mut data = Data::open(&home).unwrap();
    data.create(
        "Tasks",
        None,
        &[Column {
            name: "Name".into(),
            kind: ColType::Text,
        }],
        None,
    )
    .unwrap();
    let id = data.add_rows("tasks", 1).unwrap()[0];
    for external in [false, true] {
        let page = data.read("tasks", None, false, 10, 0).unwrap();
        let sql = "DELETE FROM tasks; INSERT INTO tasks(Name) VALUES('replacement')";
        if external {
            Data::open(&home).unwrap().write(sql).unwrap();
        } else {
            data.write(sql).unwrap();
        }
        assert_eq!(
            data.read("tasks", None, false, 10, 0).unwrap().rows[0].rowid,
            id
        );
        assert!(
            data.write_cells_at(
                "tasks",
                &[Edit {
                    rowid: id,
                    column: "Name".into(),
                    value: "stale".into()
                }],
                Some(page.revision)
            )
            .is_err()
        );
        assert_eq!(
            data.read("tasks", None, false, 10, 0).unwrap().rows[0].cells[0],
            "replacement"
        );
    }
    let page = data.read("tasks", None, false, 10, 0).unwrap();
    data.write_cells_at(
        "tasks",
        &[Edit {
            rowid: id,
            column: "Name".into(),
            value: "fresh".into(),
        }],
        Some(page.revision),
    )
    .unwrap();
}

#[test]
fn rowid_named_columns_keep_reads_edits_deletes_and_retyping_usable() {
    let scratch = Scratch::new("rowid-alias");
    let path = scratch.path().to_path_buf();
    let mut data = Data::open(&Home::App(path.clone())).unwrap();
    for alias in ["rowid", "_rowid_", "OID"] {
        let key = data
            .create(
                "Tasks",
                None,
                &[Column {
                    name: "Name".into(),
                    kind: ColType::Text,
                }],
                None,
            )
            .unwrap()
            .key;
        let id = data.add_rows(&key, 1).unwrap()[0];
        data.write_cells(
            &key,
            &[Edit {
                rowid: id,
                column: "Name".into(),
                value: "keep".into(),
            }],
        )
        .unwrap();
        data.write_column(&key, "Name", None, Some(alias)).unwrap();
        let page = data.read(&key, None, false, 10, 0).unwrap();
        assert_eq!(page.rows[0].rowid, id);
        assert_eq!(page.rows[0].cells[0], "keep");
        data.write_column(&key, alias, Some(ColType::Number), None)
            .unwrap();
        data.write_cells(
            &key,
            &[Edit {
                rowid: id,
                column: alias.into(),
                value: "42".into(),
            }],
        )
        .unwrap();
        let page = data.read(&key, None, false, 10, 0).unwrap();
        assert_eq!(page.rows[0].rowid, id);
        assert_eq!(page.rows[0].cells[0], 42);
        data.delete_rows(&key, &[id]).unwrap();
        assert!(data.read(&key, None, false, 10, 0).unwrap().rows.is_empty());
    }
}

#[test]
fn schema_changes_cannot_shadow_every_row_identifier() {
    let scratch = Scratch::new("rowid-guard");
    let path = scratch.path().to_path_buf();
    let mut data = Data::open(&Home::App(path.clone())).unwrap();
    let columns: Vec<_> = ["rowid", "_rowid_", "Name"]
        .into_iter()
        .map(|name| Column {
            name: name.into(),
            kind: ColType::Text,
        })
        .collect();
    data.create("Tasks", None, &columns, None).unwrap();
    let id = data.add_rows("tasks", 1).unwrap()[0];
    assert!(
        data.write_column("tasks", "oid", Some(ColType::Text), None)
            .is_err()
    );
    assert!(
        data.write_column("tasks", "Name", None, Some("OID"))
            .is_err()
    );
    assert!(
        data.write_column("tasks", "Name", Some(ColType::Number), Some("oid"))
            .is_err()
    );
    let mut invalid = columns.clone();
    invalid[2].name = " oid ".into();
    assert!(data.create("Invalid", None, &invalid, None).is_err());
    assert_eq!(data.list().unwrap().len(), 1);
    let page = data.read("tasks", None, false, 10, 0).unwrap();
    assert_eq!(page.rows[0].rowid, id);
    assert_eq!(page.columns[2].name, "Name");
    assert_eq!(page.columns[2].kind, ColType::Text);
    let connection = rusqlite::Connection::open(path.join("data.db")).unwrap();
    connection.execute_batch("CREATE TABLE generated (value TEXT, rowid TEXT GENERATED ALWAYS AS (value) VIRTUAL, _rowid_ TEXT); INSERT INTO generated(value) VALUES('kept')").unwrap();
    assert!(
        data.write_column("generated", "value", None, Some("oid"))
            .is_err()
    );
    data.write_column("generated", "value", Some(ColType::Number), None)
        .unwrap();
    assert_eq!(
        data.read("generated", None, false, 10, 0).unwrap().rows[0].cells[0],
        "kept"
    );
}

/// A table exports as a workbook whose sheet holds the table as shown: the
/// header first, the columns in their saved order, and each cell its type —
/// a number, a date, a TRUE or FALSE, a link, a choice with its options.
#[test]
fn a_table_exports_as_a_typed_workbook() {
    use cydonia_artifact::table::ColumnFormat;
    use std::io::Read as _;
    let scratch = Scratch::new("xlsx");
    let path = scratch.path().to_path_buf();
    let mut data = Data::open(&Home::App(path.clone())).unwrap();
    let column = |name: &str, kind| Column {
        name: name.into(),
        kind,
    };
    let key = data
        .create(
            "Tasks: Q1",
            None,
            &[
                column("Name", ColType::Text),
                column("Cost", ColType::Number),
                column("Due", ColType::Date),
                column("Done", ColType::Check),
                column("Link", ColType::Url),
                column("Stage", ColType::Select),
            ],
            None,
        )
        .unwrap()
        .key;
    data.write_option(&key, "Stage", None, "Doing").unwrap();
    data.set_column_format(&key, "Cost", ColumnFormat::DecimalPlaces(Some(2)))
        .unwrap();
    data.move_column(&key, "Stage", None, Some("Name")).unwrap();
    data.insert(
        &key,
        &[serde_json::json!({
            "Name": "Ship",
            "Cost": 3.5,
            "Due": 86400,
            "Done": 1,
            "Link": "https://cydonia.sh",
            "Stage": "Doing",
        })
        .as_object()
        .unwrap()
        .clone()],
    )
    .unwrap();

    let to = path.join("tasks.xlsx");
    data.export_xlsx(&key, None, false, &to).unwrap();
    let mut book = zip::ZipArchive::new(std::fs::File::open(&to).unwrap()).unwrap();
    let mut part = |name: &str| {
        let mut text = String::new();
        book.by_name(name)
            .unwrap()
            .read_to_string(&mut text)
            .unwrap();
        text
    };
    let workbook = part("xl/workbook.xml");
    assert!(workbook.contains("name=\"Tasks Q1\""), "{workbook}");
    let strings = part("xl/sharedStrings.xml");
    let sheet = part("xl/worksheets/sheet1.xml");
    // The header, in the saved order: Stage moved to the front.
    let first = strings.find("Stage").unwrap();
    assert!(first < strings.find("Name").unwrap(), "{strings}");
    assert!(sheet.contains("<v>3.5</v>"), "{sheet}");
    // 2 January 1970, as Excel counts days.
    assert!(sheet.contains("<v>25570</v>"), "{sheet}");
    assert!(sheet.contains("t=\"b\"><v>1</v>"), "{sheet}");
    assert!(sheet.contains("<hyperlink"), "{sheet}");
    assert!(sheet.contains("<dataValidation"), "{sheet}");
    assert!(sheet.contains("<pane"), "{sheet}");
}

#[test]
fn a_select_column_offers_the_values_its_cells_hold() {
    let scratch = Scratch::new("select");
    let path = scratch.path().to_path_buf();
    let mut data = Data::open(&Home::App(path.clone())).unwrap();
    let key = data
        .create(
            "Atlas",
            None,
            &[Column {
                name: "Kind".into(),
                kind: ColType::Select,
            }],
            None,
        )
        .unwrap()
        .key;
    data.write_option(&key, "Kind", None, "Workspace").unwrap();
    let row = |kind: &str| {
        serde_json::json!({ "Kind": kind })
            .as_object()
            .unwrap()
            .clone()
    };
    data.insert(&key, &[row("Agents"), row("Workspace"), row("Agents")])
        .unwrap();

    let options = |data: &Data| {
        data.table(&key).unwrap().column_layout.settings["Kind"]
            .select_options
            .clone()
    };
    assert_eq!(options(&data), ["Workspace", "Agents"]);

    // A value no option named is renamed like one that was added.
    data.write_option(&key, "Kind", Some("Agents"), "Agent")
        .unwrap();
    assert_eq!(options(&data), ["Workspace", "Agent"]);
    let page = data.read(&key, None, false, 10, 0).unwrap();
    assert!(page.rows.iter().all(|row| row.cells[0] != "Agents"));
}

#[test]
fn table_reference_survives_key_changes_and_is_retired_on_delete() {
    let scratch = Scratch::new("table-entry");
    let path = scratch.path().to_path_buf();
    let home = Home::Project(path.clone());
    let mut data = Data::open(&home).unwrap();
    let columns = [Column {
        name: "text".into(),
        kind: ColType::Text,
    }];
    let first = data.create("Notes", Some("notes"), &columns, None).unwrap();
    let reference = format!("#{}", first.number.unwrap());
    let renamed = data
        .update(&reference, Some("Final"), Some("final_notes"))
        .unwrap();
    assert_eq!(first.number, renamed.number);
    drop(data);
    let mut data = Data::open(&home).unwrap();
    assert_eq!(data.list().unwrap()[0].number, first.number);
    assert!(data.read(&reference, None, false, 200, 0).is_ok());
    data.remove(&reference).unwrap();
    let replacement = data
        .create("Final", Some("final_notes"), &columns, None)
        .unwrap();
    assert_ne!(replacement.number, first.number);
    assert!(data.read(&reference, None, false, 200, 0).is_err());
    drop(data);
}

#[test]
fn an_article_column_keeps_its_type_and_holds_the_reference_as_text() {
    let scratch = Scratch::new("article");
    let path = scratch.path().to_path_buf();
    let mut data = Data::open(&Home::App(path.clone())).unwrap();
    let key = data
        .create(
            "Roadmap",
            None,
            &[Column {
                name: "Spec".into(),
                kind: ColType::Article,
            }],
            None,
        )
        .unwrap()
        .key;
    let row = serde_json::json!({ "Spec": "#426" })
        .as_object()
        .unwrap()
        .clone();
    data.insert(&key, &[row]).unwrap();

    let reopened = Data::open(&Home::App(path)).unwrap();
    assert_eq!(
        reopened.table(&key).unwrap().columns[0].kind,
        ColType::Article
    );
    let page = reopened.read(&key, None, false, 10, 0).unwrap();
    assert_eq!(page.rows[0].cells[0], "#426");
}

#[test]
fn text_written_to_a_typed_column_is_read_as_its_type_or_refused() {
    let scratch = Scratch::new("typed");
    let mut data = Data::open(&Home::App(scratch.path().to_path_buf())).unwrap();
    let column = |name: &str, kind| Column {
        name: name.into(),
        kind,
    };
    let key = data
        .create(
            "Typed",
            None,
            &[
                column("Count", ColType::Number),
                column("Day", ColType::Date),
                column("Done", ColType::Check),
            ],
            None,
        )
        .unwrap()
        .key;
    let row = data.add_rows(&key, 1).unwrap()[0];
    let edit = |column: &str, text: &str| Edit {
        rowid: row,
        column: column.into(),
        value: serde_json::Value::String(text.into()),
    };
    data.write_cells(
        &key,
        &[
            edit("Count", "12"),
            edit("Day", "2026-12-16"),
            edit("Done", "yes"),
        ],
    )
    .unwrap();
    let page = data.read(&key, None, false, 10, 0).unwrap();
    let cells = &page.rows[0].cells;
    assert_eq!(cells[0], 12);
    assert_eq!(cells[1], 1_797_379_200i64);
    assert_eq!(cells[2], 1);

    // Nothing of a refused batch is written.
    assert!(
        data.write_cells(&key, &[edit("Count", "7"), edit("Done", "maybe")])
            .is_err()
    );
    assert!(data.write_cells(&key, &[edit("Count", "abc")]).is_err());
    let page = data.read(&key, None, false, 10, 0).unwrap();
    assert_eq!(page.rows[0].cells[0], 12);
}

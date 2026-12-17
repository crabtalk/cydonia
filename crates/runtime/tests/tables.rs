//! The tables handler, and the table tools the runtime answers.

use artifact::{
    table::{ColType, Column, Home, rows::Edit},
    testing::Scratch,
};
use cydonia_runtime::Runtime;
use mcp::{
    Server,
    testing::{refused, said},
    tool::{Answer, Outcome},
    tools,
};
use protocol::{
    projects::Handler as _,
    table::{Event, Write},
    tables::Handler as _,
};
use serde_json::{Value, json};
use std::{
    path::Path,
    sync::{Arc, atomic::AtomicBool},
    time::Duration,
};

/// A runtime answering the tools, with `projects` open, and a server over
/// the table and project tools.
struct Served {
    runtime: Runtime,
    server: Server,
}

impl Served {
    fn new(projects: &[&Scratch]) -> Self {
        let mut runtime = Runtime::load();
        runtime.serve_tools();
        for project in projects {
            runtime.open_project(project.path().to_path_buf());
        }
        let server = Server::new()
            .mount(&tools::table::TOOLS)
            .mount(&tools::project::TOOLS)
            .deletes(Arc::new(AtomicBool::new(true)));
        Self { runtime, server }
    }

    /// Call tool `name` on a thread of its own, polling the runtime until
    /// it answers.
    fn call(&mut self, name: &str, args: Value, at: Option<&Path>) -> Outcome {
        let (runtime, server) = (&mut self.runtime, &self.server);
        std::thread::scope(|scope| {
            let call = scope.spawn(|| server.call(name, args, at));
            while !call.is_finished() {
                runtime.poll();
                runtime.settle_tables();
                std::thread::sleep(Duration::from_millis(1));
            }
            call.join().unwrap()
        })
    }
}

fn project_home(scratch: &Scratch) -> Home {
    Home::Project(scratch.path().to_path_buf())
}

fn call(server: &mut Served, scratch: &Scratch, name: &str, args: Value) -> Answer {
    server
        .call(name, args, Some(scratch.path()))
        .unwrap_or_else(|_| panic!("{name} failed"))
}

/// A table `Tasks` with a text column `Name` and `rows` empty rows.
fn tasks(runtime: &mut Runtime, home: Home, rows: i64) -> String {
    let key = runtime
        .create_table(
            home.clone(),
            "Tasks".into(),
            None,
            vec![Column {
                name: "Name".into(),
                kind: ColType::Text,
            }],
        )
        .unwrap()
        .key;
    runtime.add_rows(home, key.clone(), rows).unwrap();
    runtime.take();
    key
}

#[test]
fn an_edit_is_applied_and_its_table_emitted_as_written() {
    let scratch = Scratch::new("written");
    let mut runtime = Runtime::load();
    let key = tasks(&mut runtime, project_home(&scratch), 1);
    runtime
        .write_cells(
            project_home(&scratch),
            "Tasks".into(),
            vec![Edit {
                rowid: 1,
                column: "Name".into(),
                value: json!("Draft"),
            }],
            None,
        )
        .unwrap();
    let events = runtime.take().tables;
    assert!(matches!(
        &events[..],
        [Event::Written { home, table, answer: None }]
            if *home == project_home(&scratch) && table.key == key && table.rows == 1
    ));
    let page = runtime
        .page(project_home(&scratch), key, None, 0, 10)
        .unwrap();
    assert_eq!(page.rows[0].cells[0], json!("Draft"));
}

#[test]
fn a_page_asked_for_arrives_with_its_ticket_once_polled() {
    let scratch = Scratch::new("paged");
    let mut runtime = Runtime::load();
    let key = tasks(&mut runtime, project_home(&scratch), 5);
    runtime.read_page(project_home(&scratch), key.clone(), None, 2, 2, 7);
    runtime.read_page(project_home(&scratch), "Missing".into(), None, 0, 2, 8);
    runtime.settle_tables();
    assert!(runtime.take().tables.is_empty());
    runtime.poll();
    let events = runtime.take().tables;
    let [
        Event::Paged {
            ticket: 7,
            offset: 2,
            page: Ok(page),
            ..
        },
        Event::Paged {
            ticket: 8,
            page: Err(_),
            ..
        },
    ] = &events[..]
    else {
        panic!("not paged in order: {events:?}");
    };
    assert_eq!((page.total, page.offset, page.rows.len()), (5, 2, 2));
    assert_eq!(page.key, key);
    runtime.read_more(
        project_home(&scratch),
        key,
        None,
        page.continuation().unwrap(),
        2,
        9,
    );
    runtime.settle_tables();
    assert!(runtime.take().tables.is_empty());
    runtime.poll();
    assert!(matches!(
        &runtime.take().tables[..],
        [Event::Continued { ticket: 9, rows: Ok(Some(rows)), .. }]
            if rows.len() == 1 && rows[0].rowid == 5
    ));
}

#[test]
fn writes_asked_are_answered_in_order_with_the_revisions_they_moved_between() {
    let scratch = Scratch::new("asked");
    let mut runtime = Runtime::load();
    let key = tasks(&mut runtime, project_home(&scratch), 1);
    let project = project_home(&scratch);
    let drawn = runtime
        .page(project.clone(), key.clone(), None, 0, 10)
        .unwrap()
        .revision;
    let cell = |value: &str, revision| Write::Cells {
        edits: vec![Edit {
            rowid: 1,
            column: "Name".into(),
            value: json!(value),
        }],
        revision: Some(revision),
    };
    runtime.write_table(project.clone(), key.clone(), Write::AddRows(1), 1);
    runtime.write_table(project.clone(), key.clone(), cell("Stale", drawn), 2);
    runtime.settle_tables();
    assert!(runtime.take().tables.is_empty());
    runtime.poll();
    let events = runtime.take().tables;
    let [
        Event::Written {
            table,
            answer: Some(added),
            ..
        },
        Event::Refused { ticket: 2, .. },
    ] = &events[..]
    else {
        panic!("not answered in order: {events:?}");
    };
    assert_eq!((added.ticket, added.from, added.rows.len()), (1, drawn, 1));
    assert_eq!(table.rows, 2);
    runtime.write_table(project.clone(), key.clone(), cell("Kept", added.to), 3);
    runtime.settle_tables();
    runtime.poll();
    assert!(matches!(
        &runtime.take().tables[..],
        [Event::Written { answer: Some(answer), .. }] if answer.ticket == 3 && answer.from == added.to
    ));
    let page = runtime.page(project, key, None, 0, 10).unwrap();
    assert_eq!(page.rows[0].cells[0], json!("Kept"));
}

#[test]
fn a_refused_edit_changes_nothing_and_emits_nothing() {
    let scratch = Scratch::new("refused");
    let mut runtime = Runtime::load();
    let key = tasks(&mut runtime, project_home(&scratch), 1);
    let project = project_home(&scratch);
    let stale = runtime
        .page(project.clone(), key.clone(), None, 0, 10)
        .unwrap()
        .revision;
    runtime.add_rows(project.clone(), key.clone(), 1).unwrap();
    runtime.take();
    let edit = |value: &str| Edit {
        rowid: 1,
        column: "Name".into(),
        value: json!(value),
    };
    assert!(
        runtime
            .write_cells(
                project.clone(),
                key.clone(),
                vec![edit("Late")],
                Some(stale)
            )
            .is_err()
    );
    assert!(
        runtime
            .write_cells(
                project.clone(),
                key.clone(),
                vec![Edit {
                    column: "Missing".into(),
                    ..edit("Nowhere")
                }],
                None,
            )
            .is_err()
    );
    assert!(runtime.take().tables.is_empty());
    let page = runtime.page(project, key, None, 0, 10).unwrap();
    assert!(page.rows[0].cells[0].is_null());
}

#[test]
fn an_app_home_holds_its_own_tables() {
    let scratch = Scratch::new("app");
    let mut runtime = Runtime::load();
    let home = Home::App(scratch.path().join("app"));
    assert_eq!(runtime.list_tables(home.clone()), Ok(Vec::new()));
    let key = tasks(&mut runtime, home.clone(), 0);
    let rows = ["Keep", "Drop"]
        .map(|name| json!({ "Name": name }).as_object().unwrap().clone())
        .to_vec();
    runtime
        .insert_rows(home.clone(), key.clone(), rows)
        .unwrap();
    runtime
        .delete_where(home.clone(), key.clone(), "Name".into(), json!("Drop"))
        .unwrap();
    let events = runtime.take().tables;
    assert_eq!(events.len(), 2);
    assert!(events.iter().all(
        |event| matches!(event, Event::Written { home: written, table, .. } if *written == home && table.number.is_none())
    ));
    let page = runtime.page(home, key, None, 0, 10).unwrap();
    assert_eq!(page.rows.len(), 1);
    assert_eq!(page.rows[0].cells[0], json!("Keep"));
    assert!(scratch.path().join("app/data.db").is_file());
}

#[test]
fn a_project_with_no_table_database_lists_none_and_refuses_reads() {
    let scratch = Scratch::new("empty");
    let mut runtime = Runtime::load();
    let project = project_home(&scratch);
    assert_eq!(runtime.list_tables(project.clone()), Ok(Vec::new()));
    assert!(
        runtime
            .page(project.clone(), "Tasks".into(), None, 0, 1)
            .is_err()
    );
    assert!(!scratch.path().join(".cydonia").exists());
}

#[test]
fn agents_create_edit_query_and_delete_tables() {
    let scratch = Scratch::new("table-lifecycle");
    let mut server = Served::new(&[&scratch]);
    let created = call(
        &mut server,
        &scratch,
        "table_create",
        json!({
            "name":"Tasks", "key":"tasks", "columns":[{"name":"Title","type":"text"}]
        }),
    )
    .data
    .unwrap();
    let reference = format!("#{}", created["number"]);
    let inserted = call(
        &mut server,
        &scratch,
        "table_insert",
        json!({
            "table":reference,"rows":[{"Title":"Draft"},{"Title":"Review"}]
        }),
    )
    .data
    .unwrap();
    let ids = inserted["rowids"].as_array().unwrap();
    call(
        &mut server,
        &scratch,
        "table_write_column",
        json!({"table":reference,"column":"Done","type":"check"}),
    );
    call(
        &mut server,
        &scratch,
        "table_write_cells",
        json!({
            "table":reference,"edits":[{"rowid":ids[0],"column":"Done","value":true}]
        }),
    );
    let page = call(
        &mut server,
        &scratch,
        "table_read",
        json!({"table":reference,"limit":1,"offset":1}),
    )
    .data
    .unwrap();
    assert_eq!(page["total"], 2);
    assert!(page.get("revision").is_none());
    assert_eq!(page["rows"][0]["rowid"], ids[1]);
    let rows = call(
        &mut server,
        &scratch,
        "table_query",
        json!({"sql":"SELECT Title FROM tasks WHERE Done = 1;"}),
    )
    .data
    .unwrap();
    assert_eq!(rows["rows"], json!([["Draft"]]));
    call(
        &mut server,
        &scratch,
        "table_rename",
        json!({"table":reference,"name":"Work"}),
    );
    assert_eq!(
        call(&mut server, &scratch, "table_read", json!({"table":"Work"}))
            .data
            .unwrap()["key"],
        "tasks"
    );
    call(
        &mut server,
        &scratch,
        "table_delete_rows",
        json!({"table":reference,"rowids":[ids[0]]}),
    );
    call(
        &mut server,
        &scratch,
        "table_write_column",
        json!({"table":reference,"column":"Title","type":"number","rename":"Name"}),
    );
    let page = call(
        &mut server,
        &scratch,
        "table_read",
        json!({"table":reference}),
    )
    .data
    .unwrap();
    assert_eq!(page["rows"][0]["rowid"], ids[1]);
    call(
        &mut server,
        &scratch,
        "table_delete_column",
        json!({"table":reference,"column":"Done"}),
    );
    let listed = call(&mut server, &scratch, "table_list", json!({}))
        .data
        .unwrap();
    assert_eq!(listed[0]["rows"], 1);
    assert_eq!(listed[0]["columns"].as_array().unwrap().len(), 1);
    call(
        &mut server,
        &scratch,
        "table_delete",
        json!({"table":reference}),
    );
    assert_eq!(
        call(&mut server, &scratch, "table_list", json!({}))
            .data
            .unwrap(),
        json!([])
    );
}

#[test]
fn url_columns_keep_their_type_and_text_values() {
    let scratch = Scratch::new("table-url");
    let mut server = Served::new(&[&scratch]);
    call(
        &mut server,
        &scratch,
        "table_create",
        json!({"name":"Sources", "key":"sources", "columns":[{"name":"Website","type":"url"}]}),
    );
    call(
        &mut server,
        &scratch,
        "table_insert",
        json!({"table":"sources", "rows":[{"Website":"https://example.com/a?x=1"},{"Website":"001"}]}),
    );
    let page = call(
        &mut server,
        &scratch,
        "table_read",
        json!({"table":"sources"}),
    )
    .data
    .unwrap();
    assert_eq!(page["columns"][0]["type"], "url");
    assert_eq!(page["rows"][0]["cells"][0], "https://example.com/a?x=1");
    assert_eq!(page["rows"][1]["cells"][0], "001");
}

#[test]
fn table_queries_cannot_write_and_internal_tables_are_not_editable() {
    let scratch = Scratch::new("table-query-boundaries");
    let mut server = Served::new(&[&scratch]);
    call(
        &mut server,
        &scratch,
        "table_create",
        json!({"name":"Items","columns":[{"name":"Value","type":"text"}]}),
    );
    assert!(
        !refused(server.call(
            "table_query",
            json!({"sql":"DELETE FROM items"}),
            Some(scratch.path())
        ))
        .is_empty()
    );
    assert!(
        !refused(server.call(
            "table_insert",
            json!({"table":"_tables","rows":[{}]}),
            Some(scratch.path())
        ))
        .is_empty()
    );
    let rows = call(&mut server, &scratch, "table_query", json!({"sql":"WITH RECURSIVE n(x) AS (VALUES(1) UNION ALL SELECT x+1 FROM n WHERE x<1200) SELECT x FROM n"})).data.unwrap();
    assert_eq!(rows["rows"].as_array().unwrap().len(), 1000);
}

#[test]
fn a_table_reference_can_name_another_open_project() {
    let first = Scratch::new("table-first");
    let second = Scratch::new("table-second");
    let mut server = Served::new(&[&first, &second]);
    let added = call(
        &mut server,
        &second,
        "table_create",
        json!({"name":"Remote","columns":[{"name":"Value","type":"number"}]}),
    )
    .data
    .unwrap();
    let project = second.path().file_name().unwrap().to_str().unwrap();
    let reference = format!("{project}#{}", added["number"]);
    let page = call(
        &mut server,
        &first,
        "table_read",
        json!({"table":reference}),
    )
    .data
    .unwrap();
    assert_eq!(page["name"], "Remote");
    assert!(
        said(server.call("project_entries", json!({}), Some(second.path()))).contains("Remote")
    );
}

#[test]
fn sheets_keep_their_ids_through_renames_and_are_never_listed_as_tables() {
    let scratch = Scratch::new("table-sheets");
    let mut server = Served::new(&[&scratch]);
    let created = call(
        &mut server,
        &scratch,
        "table_create",
        json!({"name":"Outreach","key":"outreach","columns":[{"name":"Company","type":"text"}]}),
    )
    .data
    .unwrap();
    let reference = format!("#{}", created["number"]);
    assert_eq!(created["sheets"][0]["id"], 1);
    let added = call(
        &mut server,
        &scratch,
        "table_add_sheet",
        json!({"table":reference,"name":"Leads"}),
    )
    .data
    .unwrap();
    assert_eq!(added["sheets"][1]["id"], 2);
    assert_eq!(added["sheets"][1]["name"], "Leads");
    let second = format!("{reference}/2");
    call(
        &mut server,
        &scratch,
        "table_insert",
        json!({"table":second,"rows":[{"Name":"Harbor"}]}),
    );
    call(
        &mut server,
        &scratch,
        "table_rename_sheet",
        json!({"table":reference,"sheet":"Leads","name":"Contacted"}),
    );
    let page = call(
        &mut server,
        &scratch,
        "table_read",
        json!({"table":reference,"sheet":"2"}),
    )
    .data
    .unwrap();
    assert_eq!(page["sheet"], json!({"id":2,"name":"Contacted"}));
    assert_eq!(page["rows"][0]["cells"], json!(["Harbor"]));
    assert_eq!(page["total"], 1);
    let first = call(
        &mut server,
        &scratch,
        "table_read",
        json!({"table":reference}),
    )
    .data
    .unwrap();
    assert_eq!(first["sheet"]["id"], 1);
    assert_eq!(first["total"], 0);
    // One table, however many sheets it holds.
    let listed = call(&mut server, &scratch, "table_list", json!({}))
        .data
        .unwrap();
    assert_eq!(listed.as_array().unwrap().len(), 1);
    // A sheet's rows are reached by its SQL key.
    let key = page["key"].as_str().unwrap().to_owned();
    let rows = call(
        &mut server,
        &scratch,
        "table_query",
        json!({"sql":format!("SELECT Name FROM {key}")}),
    )
    .data
    .unwrap();
    assert_eq!(rows["rows"], json!([["Harbor"]]));
    // Deleting the first sheet leaves the second, under its id, as the
    // table's; the last is kept.
    call(
        &mut server,
        &scratch,
        "table_delete_sheet",
        json!({"table":reference,"sheet":"1"}),
    );
    let left = call(&mut server, &scratch, "table_read", json!({"table":second}))
        .data
        .unwrap();
    assert_eq!(
        left["sheets"],
        json!([{"id":2,"name":"Contacted","key":"outreach"}])
    );
    assert_eq!(left["rows"][0]["cells"], json!(["Harbor"]));
    refused(server.call(
        "table_delete_sheet",
        json!({"table":reference,"sheet":"2"}),
        Some(scratch.path()),
    ));
}

#[test]
fn ranges_name_cells_in_the_sheets_own_order() {
    let scratch = Scratch::new("table-ranges");
    let mut server = Served::new(&[&scratch]);
    let created = call(
        &mut server,
        &scratch,
        "table_create",
        json!({"name":"Outreach","columns":[
            {"name":"Company","type":"text"},{"name":"Seats","type":"number"}
        ]}),
    )
    .data
    .unwrap();
    let reference = format!("#{}", created["number"]);
    let rowids = call(
        &mut server,
        &scratch,
        "table_insert",
        json!({"table":reference,"rows":[
            {"Company":"Jog"},{"Company":"Harbor"},{"Company":"Northwind"}
        ]}),
    )
    .data
    .unwrap()["rowids"]
        .clone();
    call(
        &mut server,
        &scratch,
        "table_write_cells",
        json!({"table":reference,"range":"B2:B3","values":[[40],["12"]]}),
    );
    let read = call(
        &mut server,
        &scratch,
        "table_read",
        json!({"table":format!("{reference}!A2:B3")}),
    )
    .data
    .unwrap();
    assert_eq!(read["rows"][0]["rowid"], rowids[1]);
    assert_eq!(read["rows"][0]["cells"], json!(["Harbor", 40]));
    assert_eq!(read["rows"][1]["cells"], json!(["Northwind", 12]));
    // Letters follow the columns' saved order.
    server
        .runtime
        .move_column(
            project_home(&scratch),
            "outreach".into(),
            "Seats".into(),
            None,
            Some("Company".into()),
        )
        .unwrap();
    let column = call(
        &mut server,
        &scratch,
        "table_read",
        json!({"table":reference,"range":"A:A"}),
    )
    .data
    .unwrap();
    assert_eq!(column["columns"][0]["name"], "Seats");
    assert_eq!(column["rows"].as_array().unwrap().len(), 3);
    refused(server.call(
        "table_read",
        json!({"table":reference,"range":"A4"}),
        Some(scratch.path()),
    ));
    refused(server.call(
        "table_write_cells",
        json!({"table":reference,"range":"A1:B1","values":[["one"]]}),
        Some(scratch.path()),
    ));
}

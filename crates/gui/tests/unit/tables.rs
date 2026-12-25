use crate::model::{
    host::Host, project::Project, settings::Settings, state::State, table::Table,
    workspace::Workspace,
};
use artifact::{
    table::{ColType, Column},
    testing::Scratch,
};
use bezel::gpui::{self, AppContext as _};
use futures::FutureExt as _;
use protocol::{table::Write, tables::Handler as _};
use std::path::Path;

/// Make table `name` in the project at `path` through the runtime, with a
/// text column `Name` and one empty row.
fn table(cx: &mut gpui::TestAppContext, path: &Path, name: &str) -> String {
    cx.update(|cx| {
        Host::local(cx, |runtime| {
            let project = path.to_path_buf();
            let key = runtime
                .create_table(
                    project.clone(),
                    name.into(),
                    None,
                    vec![Column {
                        name: "Name".into(),
                        kind: ColType::Text,
                    }],
                )
                .unwrap()
                .key;
            runtime.add_rows(project, key.clone(), 1).unwrap();
            key
        })
    })
}

#[gpui::test]
fn table_pages_survive_selecting_another_table(cx: &mut gpui::TestAppContext) {
    let path_scratch = Scratch::new("pages");
    let path = path_scratch.path().to_path_buf();
    let workspace = cx.new(|cx| Workspace::new(Settings::default(), State::default(), cx));
    let first = table(cx, &path, "First");
    let second = table(cx, &path, "Second");
    let (first, second) = workspace.update(cx, |workspace, cx| {
        let id = workspace.intern(crate::model::project::Machine::Local, &path);
        workspace.projects.push(Project::new(
            id,
            crate::model::project::Machine::Local,
            protocol::project::Project::new(path.clone()),
        ));
        workspace.reload_tables(id, cx).detach();
        let project = workspace.projects.last_mut().unwrap();
        project.table = project.table_ix(&first);
        project.load_table(project.table.unwrap(), cx);
        project.table = project.table_ix(&second);
        project.load_table(project.table.unwrap(), cx);
        let held = |key: &str| project.tables[project.table_ix(key).unwrap()].table.clone();
        (held(&first), held(&second))
    });
    // Taking the writes above asks for each page again.
    for _ in 0..10 {
        cx.update(|cx| cx.global::<Host>().runtime.settle_tables());
        cx.run_until_parked();
        if !cx.update(|cx| first.read(cx).reading() || second.read(cx).reading()) {
            break;
        }
    }
    cx.update(|cx| {
        assert!(
            first.read(cx).window().is_some(),
            "the first pane still needs its page"
        );
        assert!(second.read(cx).window().is_some());
    });
    std::fs::remove_dir_all(path).unwrap();
}

#[gpui::test]
fn table_archive_targets_its_project(cx: &mut gpui::TestAppContext) {
    let first_scratch = Scratch::new("first");
    let first = first_scratch.path().to_path_buf();
    let second_scratch = Scratch::new("second");
    let second = second_scratch.path().to_path_buf();
    let mut settings = Settings::default();
    settings.features.tables = true;
    let workspace = cx.new(|cx| Workspace::new(settings, State::default(), cx));
    for path in [&first, &second] {
        table(cx, path, "Tasks");
    }
    let archived = workspace.update(cx, |workspace, cx| {
        for path in [&first, &second] {
            let id = workspace.intern(crate::model::project::Machine::Local, path);
            workspace.projects.push(Project::new(
                id,
                crate::model::project::Machine::Local,
                protocol::project::Project::new(path.clone()),
            ));
            workspace.reload_tables(id, cx).detach();
        }
        let entry = workspace.table_member(1, 0).unwrap().into_entry().unwrap();
        workspace.archive_table(&entry, true, cx)
    });
    cx.update(|cx| cx.global::<Host>().runtime.settle_tables());
    cx.run_until_parked();
    assert_eq!(archived.now_or_never(), Some(Ok(())));
    workspace.update(cx, |workspace, cx| {
        assert!(
            !workspace.projects[0].tables[0]
                .table
                .read(cx)
                .record
                .archived
        );
        assert!(
            workspace.projects[1].tables[0]
                .table
                .read(cx)
                .record
                .archived
        );
    });
    for path in [first, second] {
        std::fs::remove_dir_all(path).unwrap();
    }
}

#[gpui::test]
fn editing_a_table_keeps_other_projects_and_loaded_pages_intact(cx: &mut gpui::TestAppContext) {
    let first_scratch = Scratch::new("write-first");
    let first = first_scratch.path().to_path_buf();
    let second_scratch = Scratch::new("write-second");
    let second = second_scratch.path().to_path_buf();
    let mut settings = Settings::default();
    settings.features.tables = true;
    let workspace = cx.new(|cx| Workspace::new(settings, State::default(), cx));
    for path in [&first, &second] {
        table(cx, path, "Tasks");
    }
    let settle = |cx: &mut gpui::TestAppContext| {
        for _ in 0..2 {
            cx.update(|cx| cx.global::<Host>().runtime.settle_tables());
            cx.run_until_parked();
        }
    };
    let (entry, source) = workspace.update(cx, |workspace, cx| {
        for path in [&first, &second] {
            let id = workspace.intern(crate::model::project::Machine::Local, path);
            workspace.projects.push(Project::new(
                id,
                crate::model::project::Machine::Local,
                protocol::project::Project::new(path.clone()),
            ));
            workspace.reload_tables(id, cx).detach();
            workspace.projects.last().unwrap().load_table(0, cx);
        }
        let entry = workspace.table_member(1, 0).unwrap().into_entry().unwrap();
        let source = workspace.table_entity(&entry).unwrap().clone();
        drop(workspace.write_table(
            &entry,
            Write::Cells {
                edits: vec![Table::cell_edit(1, "Name".into(), "Second project".into())],
                revision: None,
            },
            cx,
        ));
        (entry, source)
    });
    settle(cx);
    let renamed = workspace.update(cx, |workspace, cx| {
        assert_eq!(
            source.read(cx).window().unwrap().rows[0].cells[0],
            "Second project"
        );
        assert!(
            workspace.projects[0].tables[0]
                .table
                .read(cx)
                .window()
                .unwrap()
                .rows[0]
                .cells[0]
                .is_null()
        );
        let renamed = workspace.rename_table(&entry, "Renamed".into(), cx);
        let project = workspace.projects[1].id;
        workspace.reload_tables(project, cx).detach();
        renamed
    });
    settle(cx);
    assert_eq!(renamed.now_or_never(), Some(Ok(())));
    workspace.update(cx, |workspace, cx| {
        assert_eq!(*workspace.table_entity(&entry).unwrap(), source);
        assert_eq!(source.read(cx).window().unwrap().name, "Renamed");
        assert_eq!(
            workspace.projects[0].tables[0].table.read(cx).record.name,
            "Tasks"
        );
    });
    for path in [first, second] {
        std::fs::remove_dir_all(path).unwrap();
    }
}

#[gpui::test]
fn queued_writes_are_drawn_before_they_are_answered(cx: &mut gpui::TestAppContext) {
    let scratch = Scratch::new("held-writes");
    let path = scratch.path().to_path_buf();
    let mut settings = Settings::default();
    settings.features.tables = true;
    let workspace = cx.new(|cx| Workspace::new(settings, State::default(), cx));
    table(cx, &path, "Tasks");
    let settle = |cx: &mut gpui::TestAppContext| {
        for _ in 0..4 {
            cx.update(|cx| cx.global::<Host>().runtime.settle_tables());
            cx.run_until_parked();
        }
    };
    let (entry, source) = workspace.update(cx, |workspace, cx| {
        let id = workspace.intern(crate::model::project::Machine::Local, &path);
        workspace.projects.push(Project::new(
            id,
            crate::model::project::Machine::Local,
            protocol::project::Project::new(path.clone()),
        ));
        workspace.reload_tables(id, cx).detach();
        workspace.projects.last().unwrap().load_table(0, cx);
        let entry = workspace.table_member(0, 0).unwrap().into_entry().unwrap();
        let source = workspace.table_entity(&entry).unwrap().clone();
        (entry, source)
    });
    settle(cx);
    workspace.update(cx, |workspace, cx| {
        drop(workspace.write_table(
            &entry,
            Write::Cells {
                edits: vec![Table::cell_edit(1, "Name".into(), "Typed".into())],
                revision: None,
            },
            cx,
        ));
        let row = serde_json::Map::from_iter([("Name".to_owned(), "Added".into())]);
        drop(workspace.write_table(&entry, Write::Insert(vec![row]), cx));
        let width = Write::ColumnWidth {
            column: "Name".into(),
            width: 240,
        };
        drop(workspace.write_table(&entry, width, cx));
        let table = source.read(cx);
        assert_eq!(table.window().unwrap().rows[0].cells[0], "Typed");
        assert_eq!(table.record.column_layout.settings["Name"].width, Some(240));
        assert_eq!(
            table
                .adding()
                .map(|row| row["Name"].clone())
                .collect::<Vec<_>>(),
            ["Added"]
        );
    });
    settle(cx);
    source.read_with(cx, |table, _| {
        let page = table.window().unwrap();
        let names: Vec<_> = page.rows.iter().map(|row| row.cells[0].clone()).collect();
        assert_eq!(names, ["Typed", "Added"]);
        assert_eq!(table.adding().count(), 0);
        assert_eq!(table.record.column_layout.settings["Name"].width, Some(240));
    });
}

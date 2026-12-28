use crate::{
    model::{host::Host, settings::Settings, state},
    view::{sidebar::Row, table::Cell, window::root::Cydonia},
};
use artifact::{
    table::{ColType, Column},
    testing::Scratch,
};
use bezel::{
    gpui,
    theme::{Appearance, Theme},
};
use protocol::tables::Handler as _;

#[gpui::test]
fn failed_table_edits_reopen_the_draft_and_failed_archives_keep_the_tab(
    cx: &mut gpui::TestAppContext,
) {
    let scratch = Scratch::new("table-editing");
    let path = scratch.path().to_path_buf();
    std::fs::create_dir_all(path.join("config")).unwrap();
    unsafe {
        std::env::set_var("XDG_CONFIG_HOME", path.join("config"));
    }
    cx.update(|cx| Theme::install(Appearance::Light, cx));
    let mut settings = Settings::default();
    settings.features.tables = true;
    let window =
        cx.add_window(|window, cx| Cydonia::new(settings, state::State::default(), window, cx));
    let project = path.clone();
    let key = cx.update(|cx| {
        Host::local(cx, |runtime| {
            let key = runtime
                .tables()
                .create_table(
                    project.clone(),
                    "Tasks".into(),
                    None,
                    vec![Column {
                        name: "Name".into(),
                        kind: ColType::Text,
                    }],
                )
                .unwrap()
                .key;
            runtime
                .tables()
                .add_rows(project.clone(), key.clone(), 1)
                .unwrap();
            key
        })
    });
    let first = |cx: &mut gpui::App| {
        Host::local(cx, |runtime| {
            runtime
                .tables()
                .page(project.clone(), key.clone(), None, 0, 1)
        })
        .unwrap()
        .rows[0]
            .cells[0]
            .clone()
    };
    let settle = |cx: &mut gpui::TestAppContext| {
        for _ in 0..3 {
            cx.update(|cx| cx.global::<Host>().runtime.settle_tables());
            cx.run_until_parked();
        }
    };
    let connection = rusqlite::Connection::open(path.join(".cydonia/data.db")).unwrap();
    connection.execute_batch("CREATE TRIGGER reject_edit BEFORE UPDATE ON tasks BEGIN SELECT RAISE(ABORT, 'edit refused'); END;").unwrap();
    let (member, entry, source, view) = window
        .update(cx, |root, window, cx| {
            let member = root.workspace.update(cx, |workspace, cx| {
                workspace.open_project(path.clone(), cx);
                let member = workspace.table_member(0, 0).unwrap();
                workspace.open_tab(member.clone(), crate::model::workspace::Opening::Kept, cx);
                member
            });
            let entry = member.clone().into_entry().unwrap();
            let source = root
                .workspace
                .read(cx)
                .table_entity(&entry)
                .unwrap()
                .clone();
            root.sync_leaves(window, cx);
            root.sync_items(cx);
            let view = root.table_view_of(Some(&member), cx).unwrap();
            view.update(cx, |view, cx| {
                view.cell = Some(Cell::Value {
                    rowid: 1,
                    column: "Name".into(),
                });
                view.cell_field
                    .update(cx, |field, cx| field.set_content("Keep this draft", cx));
                view.commit_cell(cx);
                assert!(view.cell.is_none());
            });
            (member, entry, source, view)
        })
        .unwrap();
    settle(cx);
    window
        .update(cx, |_, _, cx| {
            view.update(cx, |view, cx| {
                assert!(view.cell.is_some());
                assert_eq!(view.cell_field.read(cx).content(), "Keep this draft");
                assert!(
                    source
                        .read(cx)
                        .error
                        .as_ref()
                        .unwrap()
                        .contains("edit refused")
                );
                connection
                    .execute_batch("DROP TRIGGER reject_edit")
                    .unwrap();
                view.commit_cell(cx);
            });
        })
        .unwrap();
    settle(cx);
    window
        .update(cx, |root, _, cx| {
            assert_eq!(first(cx), "Keep this draft");
            assert!(view.read(cx).cell.is_none());
            view.update(cx, |view, cx| {
                view.cell = Some(Cell::Value {
                    rowid: 1,
                    column: "Name".into(),
                });
                view.cell_field
                    .update(cx, |field, cx| field.set_content("After schema change", cx));
            });
            connection
                .execute_batch("ALTER TABLE tasks ADD COLUMN Priority TEXT")
                .unwrap();
            root.workspace.update(cx, |workspace, cx| {
                workspace.reload_project(entry.project, cx)
            });
            view.update(cx, |view, cx| {
                assert!(view.cell.is_some());
                view.commit_cell(cx);
            });
        })
        .unwrap();
    settle(cx);
    let row = window
        .update(cx, |root, window, cx| {
            assert_eq!(first(cx), "After schema change");
            let row = Row::Entry {
                project: entry.project,
                showing: crate::model::workspace::Showing::Table(key.clone()),
            };
            connection.execute_batch("CREATE TRIGGER reject_archive BEFORE UPDATE ON _tables WHEN NEW.archived = 1 BEGIN SELECT RAISE(ABORT, 'archive refused'); END;").unwrap();
            root.archive_entry(&row, true, window, cx);
            row
        })
        .unwrap();
    settle(cx);
    window
        .update(cx, |root, window, cx| {
            assert!(!source.read(cx).record.archived);
            assert!(
                root.workspace
                    .read(cx)
                    .strip()
                    .iter()
                    .any(|slot| slot.entry() == Some(&member))
            );
            assert!(
                source
                    .read(cx)
                    .error
                    .as_ref()
                    .unwrap()
                    .contains("archive refused")
            );
            connection
                .execute_batch("DROP TRIGGER reject_archive")
                .unwrap();
            view.update(cx, |view, cx| {
                view.cell = Some(Cell::Value {
                    rowid: 1,
                    column: "Name".into(),
                });
                view.cell_field
                    .update(cx, |field, cx| field.set_content("Before the archive", cx));
            });
            root.archive_entry(&row, true, window, cx);
        })
        .unwrap();
    settle(cx);
    window
        .update(cx, |root, _, cx| {
            assert_eq!(first(cx), "Before the archive");
            assert!(source.read(cx).record.archived);
            assert!(
                !root
                    .workspace
                    .read(cx)
                    .strip()
                    .iter()
                    .any(|slot| slot.entry() == Some(&member))
            );
            assert!(
                root.workspace
                    .read(cx)
                    .project(entry.project)
                    .unwrap()
                    .tables
                    .iter()
                    .all(|held| held.table.read(cx).record.archived)
            );
            root.close_project(0, cx);
            assert!(root.workspace.read(cx).projects.is_empty());
        })
        .unwrap();
}

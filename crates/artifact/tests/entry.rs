use cydonia_artifact::{
    entry::{self, Registry},
    kind::Kind,
    project::Project as _,
    session::number::Number,
    testing::Scratch,
};

#[test]
fn numbers_survive_reopen_rename_and_deletion_without_reuse() {
    let scratch = Scratch::new("entry-lifecycle");
    let mut registry = Registry::open(scratch.path()).unwrap();
    let article = registry.number(Kind::Article, "same").unwrap();
    let table = registry.number(Kind::Table, "same").unwrap();
    assert_eq!((article, table), (1, 2));
    registry.rename(Kind::Table, "same", "renamed").unwrap();
    drop(registry);
    let mut registry = Registry::open(scratch.path()).unwrap();
    assert_eq!(registry.number(Kind::Table, "renamed").unwrap(), table);
    assert_eq!(
        registry.resolve(Kind::Article, article).unwrap().as_deref(),
        Some("same")
    );
    assert_eq!(registry.resolve(Kind::Board, article).unwrap(), None);
    registry.remove(Kind::Table, "renamed").unwrap();
    assert_eq!(registry.resolve(Kind::Table, table).unwrap(), None);
    assert!(registry.number(Kind::Table, "renamed").unwrap() > table);
}

#[test]
fn concurrent_connections_allocate_unique_and_consistent_numbers() {
    let scratch = Scratch::new("entry-concurrent");
    let barrier = std::sync::Barrier::new(8);
    let assigned = std::thread::scope(|scope| {
        let tasks: Vec<_> = (0..8)
            .map(|ix| {
                let barrier = &barrier;
                let root = scratch.path();
                scope.spawn(move || {
                    barrier.wait();
                    let mut registry = Registry::open(root).unwrap();
                    let shared = registry.number(Kind::Article, "shared").unwrap();
                    let own = registry.number(Kind::Board, &ix.to_string()).unwrap();
                    (shared, own)
                })
            })
            .collect();
        tasks
            .into_iter()
            .map(|task| task.join().unwrap())
            .collect::<Vec<_>>()
    });
    assert!(assigned.iter().all(|(shared, _)| *shared == assigned[0].0));
    let unique: std::collections::HashSet<_> = assigned.iter().map(|(_, own)| *own).collect();
    assert_eq!(unique.len(), 8);
    assert!(!unique.contains(&assigned[0].0));
}

#[test]
fn legacy_content_gets_stable_numbers_and_empty_projects_stay_empty() {
    let scratch = Scratch::new("entry-legacy");
    assert!(entry::list(scratch.path()).unwrap().is_empty());
    assert!(entry::find(scratch.path(), 1).unwrap().is_none());
    assert!(!scratch.path().join(".cydonia").exists());
    let root = scratch.store().init().unwrap();
    std::fs::create_dir_all(root.join("boards")).unwrap();
    std::fs::write(root.join("boards/legacy.toml"), "name = \"Old board\"\n").unwrap();
    std::fs::create_dir_all(root.join("articles/legacy")).unwrap();
    std::fs::write(root.join("articles/legacy/content.md"), "old content").unwrap();
    let first = entry::list(scratch.path()).unwrap();
    assert_eq!(first.len(), 2);
    assert_ne!(first[0].number, first[1].number);
    let again = entry::list(scratch.path()).unwrap();
    assert_eq!(
        serde_json::to_value(first).unwrap(),
        serde_json::to_value(again).unwrap()
    );
    for entry in entry::list(scratch.path()).unwrap() {
        let found = entry::find(scratch.path(), entry.number).unwrap();
        assert_eq!(
            serde_json::to_value(found).unwrap(),
            serde_json::to_value(entry).unwrap()
        );
    }
    assert!(entry::find(scratch.path(), 99).unwrap().is_none());
    let board = scratch.store().boards().remove(0);
    assert!(board.number.is_some());
    assert_eq!(
        std::fs::read_to_string(root.join("articles/legacy/content.md")).unwrap(),
        "old content"
    );
}

#[test]
fn archived_sessions_are_discoverable_and_readable() {
    let scratch = Scratch::new("entry-session");
    let root = scratch.store().init().unwrap().join("sessions");
    std::fs::create_dir_all(&root).unwrap();
    std::fs::write(root.join("old.json"), r#"{"agent":"codex","title":"Draft","name":"Saved chat","updated":1,"closed":true,"items":[]}"#).unwrap();
    let catalog = entry::list(scratch.path()).unwrap();
    assert_eq!(catalog.len(), 1);
    let session = &catalog[0];
    assert_eq!(session.kind, Kind::Session);
    assert_eq!(session.title, "Saved chat");
    assert!(session.archived);
    assert_eq!(
        scratch.store().sessions()[0].number,
        Some(Number::project(session.number))
    );
    assert_eq!(
        entry::read(scratch.path(), session).unwrap()["agent"],
        "codex"
    );
    let found = entry::find(scratch.path(), session.number)
        .unwrap()
        .unwrap();
    assert_eq!((found.title, found.archived), ("Saved chat".into(), true));
    scratch.store().remove_session("old").unwrap();
    assert!(entry::list(scratch.path()).unwrap().is_empty());
    assert!(
        entry::find(scratch.path(), session.number)
            .unwrap()
            .is_none()
    );
    assert_eq!(
        Registry::open(scratch.path())
            .unwrap()
            .resolve(Kind::Session, session.number)
            .unwrap(),
        None
    );
}

#[test]
fn table_previews_are_bounded_and_quote_identifiers() {
    let scratch = Scratch::new("entry-preview");
    let root = scratch.store().init().unwrap();
    let connection = rusqlite::Connection::open(root.join("data.db")).unwrap();
    connection.execute_batch("CREATE TABLE \"a\"\"b\" (value TEXT); WITH RECURSIVE n(x) AS (SELECT 1 UNION ALL SELECT x + 1 FROM n WHERE x < 201) INSERT INTO \"a\"\"b\" SELECT x FROM n;").unwrap();
    let catalog = entry::list(scratch.path()).unwrap();
    assert_eq!(catalog.len(), 1);
    let content = entry::read(scratch.path(), &catalog[0]).unwrap();
    assert_eq!(content["rows"].as_array().unwrap().len(), 200);
    assert_eq!(content["total"], 201);
    assert_eq!(content["key"], "a\"b");
    let found = entry::find(scratch.path(), catalog[0].number)
        .unwrap()
        .unwrap();
    assert_eq!((found.kind, found.id.as_str()), (Kind::Table, "a\"b"));
}

/// A session with an agent takes the agent's next number in the project, one
/// past the highest it ever gave, and none among the entries. A session with
/// a project number keeps it.
#[test]
fn an_agent_numbers_its_own_sessions_and_never_gives_one_twice() {
    let scratch = Scratch::new("agent-sessions");
    let store = scratch.store();
    let old = store.create_session().unwrap();
    let kept = store.number(Kind::Session, &old).unwrap();
    assert_eq!(
        store.number_agent_session("claude", &old).unwrap(),
        Number::project(kept)
    );

    let first = store.create_session().unwrap();
    let second = store.create_session().unwrap();
    let other = store.create_session().unwrap();
    assert_eq!(
        store.number_agent_session("claude", &first).unwrap(),
        Number::agent("claude", 1)
    );
    assert_eq!(
        store.number_agent_session("claude", &second).unwrap(),
        Number::agent("claude", 2)
    );
    assert_eq!(
        store.number_agent_session("codex", &other).unwrap(),
        Number::agent("codex", 1)
    );
    assert_eq!(
        store.session_number(&first, true).unwrap(),
        Some(Number::agent("claude", 1))
    );
    assert_eq!(
        store.resolve_session(&Number::agent("claude", 2)).unwrap(),
        Some(second.clone())
    );

    store.retire(Kind::Session, &second).unwrap();
    assert_eq!(
        store.resolve_session(&Number::agent("claude", 2)).unwrap(),
        None
    );
    let third = store.create_session().unwrap();
    assert_eq!(
        store.number_agent_session("claude", &third).unwrap(),
        Number::agent("claude", 3)
    );
    let unnumbered = store.create_session().unwrap();
    assert_eq!(store.session_number(&unnumbered, true).unwrap(), None);
}

/// A session moved to another handle is called by a number there and still
/// found by the one it left, which that handle never gives again. It keeps its
/// `n` where the new handle never gave it, and gets its old number back when
/// it returns.
#[test]
fn a_session_moved_to_another_handle_answers_to_both_numbers() {
    let scratch = Scratch::new("moved-sessions");
    let store = scratch.store();
    let ids: Vec<String> = (0..4).map(|_| store.create_session().unwrap()).collect();
    for id in &ids[..2] {
        store.number_agent_session("claude", id).unwrap();
    }
    store.number_agent_session("neon", &ids[2]).unwrap();

    assert_eq!(
        store.move_agent_session("neon", &ids[0]).unwrap(),
        Some(Number::agent("neon", 2)),
        "neon gave 1 already"
    );
    assert_eq!(
        store.move_agent_session("ally", &ids[1]).unwrap(),
        Some(Number::agent("ally", 2))
    );
    for (number, id) in [
        (Number::agent("claude", 1), &ids[0]),
        (Number::agent("neon", 2), &ids[0]),
        (Number::agent("claude", 2), &ids[1]),
        (Number::agent("neon", 1), &ids[2]),
    ] {
        assert_eq!(store.resolve_session(&number).unwrap().as_ref(), Some(id));
    }
    assert_eq!(
        store.number_agent_session("claude", &ids[3]).unwrap(),
        Number::agent("claude", 3)
    );

    assert_eq!(
        store.move_agent_session("claude", &ids[0]).unwrap(),
        Some(Number::agent("claude", 1))
    );
    assert_eq!(
        store.former_sessions(&ids[0]).unwrap(),
        [Number::agent("neon", 2)]
    );

    store.retire(Kind::Session, &ids[1]).unwrap();
    assert_eq!(
        store.resolve_session(&Number::agent("claude", 2)).unwrap(),
        None
    );
}

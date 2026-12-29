use artifact::{
    entry,
    kind::Kind,
    project::{Project as _, fs},
    session::record::Record,
    table::{ColType, Column},
    testing::Scratch,
};
use cydonia_runtime::Runtime;
use protocol::{
    agent::Agent,
    article,
    articles::Handler as _,
    project::{Event, Project, Relabel},
    projects::Handler as _,
    sessions::Handler as _,
    tables::Handler as _,
};
use serde_json::json;
use std::path::Path;

/// A session filed in `cwd` carrying `labels`, held by `runtime`.
fn labelled_session(runtime: &mut Runtime, cwd: &Path, labels: &[&str]) -> u64 {
    let record: Record = serde_json::from_value(serde_json::json!({
        "id": "test", "agent": "test", "title": "", "name": null,
        "updated": 1, "items": [], "labels": labels
    }))
    .unwrap();
    let agent = Agent {
        name: "test".into(),
        id: None,
        command: "/bin/false".into(),
        args: Vec::new(),
        env: Default::default(),
    };
    runtime.restore(cwd.to_path_buf(), agent, Ok(record), None)
}

#[test]
fn opening_a_project_once_lists_it_and_closing_it_takes_it_off() {
    let scratch = Scratch::new("projects");
    let mut runtime = Runtime::load();

    let opened = runtime.open_project(scratch.path().to_path_buf());
    assert_eq!(opened, Project::new(scratch.path().to_path_buf()));
    assert_eq!(runtime.take().projects, vec![Event::Opened(opened.clone())]);

    let again = scratch.path().join(".");
    assert_eq!(runtime.open_project(again.clone()), opened);
    assert!(runtime.take().projects.is_empty());
    assert_eq!(
        protocol::projects::Handler::snapshot(&mut runtime),
        vec![opened]
    );

    runtime.close_project(again);
    assert_eq!(
        runtime.take().projects,
        vec![Event::Closed(scratch.path().to_path_buf())]
    );
    assert!(protocol::projects::Handler::snapshot(&mut runtime).is_empty());
}

#[test]
fn an_entry_keeps_its_number_and_another_gets_its_own() {
    let scratch = Scratch::new("projects");
    let mut runtime = Runtime::load();
    runtime.open_project(scratch.path().to_path_buf());

    let board = runtime.number(scratch.path().to_path_buf(), Kind::Board, "plan".into());
    let article = runtime.number(scratch.path().to_path_buf(), Kind::Article, "plan".into());
    assert!(board.is_some() && article.is_some());
    assert_ne!(board, article);
    assert_eq!(
        runtime.number(scratch.path().to_path_buf(), Kind::Board, "plan".into()),
        board
    );
}

#[test]
fn labelling_an_article_says_its_normalised_labels() {
    let scratch = Scratch::new("projects");
    let mut runtime = Runtime::load();
    runtime.open_project(scratch.path().to_path_buf());
    let made = runtime
        .articles()
        .create(scratch.path().to_path_buf(), "Plan".into(), String::new())
        .unwrap();
    runtime.take();

    let labels = vec!["Q3".into(), "deep research".into(), "q3".into()];
    runtime.label_entry(
        scratch.path().to_path_buf(),
        Kind::Article,
        made.id.clone(),
        labels,
    );
    let labelled: Vec<_> = runtime
        .take()
        .articles
        .into_iter()
        .filter_map(|event| match event {
            article::Event::Changed { article, .. } => Some(article),
            _ => None,
        })
        .collect();
    assert_eq!(labelled.len(), 1);
    assert_eq!(labelled[0].id, made.id);
    assert_eq!(
        labelled[0].properties.labels,
        vec!["deep-research".to_owned(), "q3".to_owned()]
    );
}

#[test]
fn labelling_in_a_project_not_open_changes_nothing() {
    let scratch = Scratch::new("projects");
    let mut runtime = Runtime::load();
    runtime.label_entry(
        scratch.path().to_path_buf(),
        Kind::Board,
        "plan".into(),
        vec!["q3".into()],
    );
    assert!(runtime.take().projects.is_empty());
}

#[test]
fn renaming_a_label_relabels_sessions_and_says_so_for_the_rest() {
    let scratch = Scratch::new("projects");
    let mut runtime = Runtime::load();
    runtime.open_project(scratch.path().to_path_buf());
    let session = labelled_session(&mut runtime, scratch.path(), &["draft", "q3"]);
    runtime.take();

    runtime.rename_label("draft".into(), "Final Copy".into());
    let relabel = Relabel {
        from: "draft".into(),
        to: Some("final-copy".into()),
    };
    assert_eq!(runtime.take().projects, vec![Event::Relabelled(relabel)]);
    assert_eq!(
        runtime.session(session).unwrap().labels,
        vec!["final-copy".to_owned(), "q3".to_owned()]
    );
}

#[test]
fn renaming_onto_a_label_in_use_merges_the_two() {
    let scratch = Scratch::new("projects");
    let mut runtime = Runtime::load();
    runtime.open_project(scratch.path().to_path_buf());
    let session = labelled_session(&mut runtime, scratch.path(), &["draft", "q3"]);

    runtime.rename_label("draft".into(), "q3".into());
    assert_eq!(
        runtime.session(session).unwrap().labels,
        vec!["q3".to_owned()]
    );
}

#[test]
fn deleting_a_label_takes_it_off() {
    let scratch = Scratch::new("projects");
    let mut runtime = Runtime::load();
    runtime.open_project(scratch.path().to_path_buf());
    let session = labelled_session(&mut runtime, scratch.path(), &["draft", "q3"]);
    runtime.take();

    runtime.delete_label("draft".into());
    let relabel = Relabel {
        from: "draft".into(),
        to: None,
    };
    assert_eq!(runtime.take().projects, vec![Event::Relabelled(relabel)]);
    assert_eq!(
        runtime.session(session).unwrap().labels,
        vec!["q3".to_owned()]
    );
}

#[test]
fn opening_a_project_holds_its_filed_sessions_and_deleting_one_removes_its_record() {
    let scratch = Scratch::new("projects");
    let store = fs::Project::new(scratch.path());
    for (id, closed) in [("kept", false), ("archived", true)] {
        let record: Record = serde_json::from_value(serde_json::json!({
            "id": id, "agent": "test", "title": "", "name": null,
            "updated": 1, "items": [], "closed": closed
        }))
        .unwrap();
        store.save_session(&record).unwrap();
    }
    let mut runtime = Runtime::load();

    runtime.open_project(scratch.path().to_path_buf());
    let events = runtime.take().projects;
    assert!(matches!(&events[0], Event::Opened(opened) if opened.path == scratch.path()));
    let held: Vec<u64> = events[1..]
        .iter()
        .map(|event| match event {
            Event::SessionHeld { project, session } if *project == scratch.path() => *session,
            other => panic!("not a session held in the project: {other:?}"),
        })
        .collect();
    let filed = |runtime: &Runtime, record: &str| {
        held.iter()
            .copied()
            .find(|id| runtime.session(*id).unwrap().record.as_deref() == Some(record))
    };
    assert_eq!(held.len(), 2);
    let archived = filed(&runtime, "archived").unwrap();
    assert!(filed(&runtime, "kept").is_some());

    runtime.delete(archived);
    runtime.settle_writes();
    assert!(runtime.session(archived).is_none());
    assert!(store.session("archived").is_none());
    assert!(store.session("kept").is_some());
}

/// An app and the agents' catalog number articles and tables from one
/// sequence, and the catalog reads each back by its number.
#[test]
fn app_and_agent_catalog_share_article_and_table_numbers() {
    let scratch = Scratch::new("catalog");
    let runtime = Runtime::load();
    let article = runtime
        .articles()
        .create(scratch.path().to_path_buf(), String::new(), String::new())
        .unwrap();
    let project = scratch.path().to_path_buf();
    let table = runtime
        .tables()
        .create_table(
            project.clone(),
            "Notes".into(),
            None,
            vec![Column {
                name: "text".into(),
                kind: ColType::Text,
            }],
        )
        .unwrap();
    assert_ne!(article.number, table.number);
    let row = json!({ "text": "hello" });
    runtime
        .tables()
        .insert_rows(
            project,
            table.key.clone(),
            vec![row.as_object().unwrap().clone()],
        )
        .unwrap();
    let catalog = entry::list(scratch.path()).unwrap();
    let found = catalog
        .iter()
        .find(|entry| entry.kind == Kind::Article)
        .unwrap();
    assert_eq!(Some(found.number), article.number);
    let found = catalog
        .iter()
        .find(|entry| entry.kind == Kind::Table)
        .unwrap();
    assert_eq!(Some(found.number), table.number);
    let content = entry::read(scratch.path(), found).unwrap();
    assert_eq!(content["rows"][0][0], "hello");
    runtime
        .articles()
        .remove(scratch.path().to_path_buf(), article.id);
    runtime.settle_writes();
    assert_eq!(entry::list(scratch.path()).unwrap().len(), 1);
}

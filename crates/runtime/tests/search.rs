//! A search across the open projects' entries, as a window asks for it, and
//! the MCP tools' session search, which reach the one search.

use crate::common::{Scratch, open, with};
use artifact::{kind::Kind, project::Project as _};
use mcp::testing::said;
use protocol::{
    articles::Handler as _,
    project::{Event, Found},
    projects::Handler as _,
};
use serde_json::json;

/// What a window's search for `query` is answered with.
fn found(query: &str) -> Vec<Found> {
    with(|runtime| {
        runtime.search(query.to_owned(), 7);
        runtime.settle_files();
        runtime.poll();
        runtime
            .take()
            .projects
            .into_iter()
            .find_map(|event| match event {
                Event::Found { ticket: 7, found } => Some(found),
                _ => None,
            })
            .expect("the search is answered")
    })
}

#[test]
fn an_open_article_is_searched_as_the_runtime_holds_it() {
    let scratch = Scratch::new("search-unsaved");
    let article = scratch
        .store()
        .create_article("# Notes\n\nsaved words\n")
        .unwrap();
    open(scratch.path());
    with(|runtime| {
        runtime.articles().open(
            scratch.path().to_path_buf(),
            article.id.clone(),
            1,
            "# Notes\n\nunsaved pump\n".to_owned(),
            None,
        )
    });

    let hits = found("unsaved pump");
    assert_eq!(hits.len(), 1);
    assert_eq!(
        (hits[0].kind, hits[0].id.as_str()),
        (Kind::Article, &*article.id)
    );
    assert!(found("saved words").is_empty());
}

#[test]
fn a_project_not_open_is_not_searched() {
    let held = Scratch::new("search-held");
    let closed = Scratch::new("search-closed");
    held.store().create_article("# Notes\n\npump\n").unwrap();
    closed.store().create_article("# Notes\n\npump\n").unwrap();
    open(held.path());

    let hits = found("pump");
    assert_eq!(hits.len(), 1);
    assert_eq!(hits[0].root, held.path());
}

#[test]
fn each_entry_is_found_once_at_its_best_match() {
    let scratch = Scratch::new("search-best");
    let store = scratch.store();
    let design = store.create_design("Pump settings").unwrap();
    let article = store
        .create_article("# Notes\n\nfirst pump\n\nsecond pump\n")
        .unwrap();
    open(scratch.path());

    let hits = found("pump");
    assert_eq!(hits.len(), 2);
    let design = hits.iter().find(|hit| hit.id == design.id).unwrap();
    assert!(design.in_title);
    let article = hits.iter().find(|hit| hit.id == article.id).unwrap();
    assert!(!article.in_title);
    assert_eq!(article.snippet, Some(("first pump".to_owned(), 6..10)));
}

#[test]
fn a_session_search_answers_turn_references() {
    let scratch = Scratch::new("session-search");
    let server = scratch.server();
    let first = scratch.file_session(&[("where is the parser", "in artifact"), ("thanks", "ok")]);
    let second = scratch.file_session(&[("hello", "hi"), ("PARSER again", "yes")]);

    let hits = said(server.call(
        "session_search",
        json!({ "query": "parser" }),
        Some(scratch.path()),
    ));

    assert!(
        hits.contains(&format!("{first}:1 Talk — where is the parser")),
        "{hits}"
    );
    assert!(
        hits.contains(&format!("{second}:2 Talk — PARSER again")),
        "{hits}"
    );
    assert!(!hits.contains(&format!("{first}:2")), "{hits}");

    let one = said(server.call(
        "session_search",
        json!({ "query": "parser", "session": second }),
        Some(scratch.path()),
    ));
    assert!(!one.contains(&first), "{one}");
}

/// A query is found however the file had to escape it.
#[test]
fn a_session_query_with_quotes_is_found() {
    let scratch = Scratch::new("session-search-quotes");
    let server = scratch.server();
    let at = scratch.file_session(&[(r#"say "hi" to C:\temp"#, "ok")]);

    let hits = said(server.call(
        "session_search",
        json!({ "query": r#""HI" to c:\"# }),
        Some(scratch.path()),
    ));

    assert!(hits.contains(&format!("{at}:1")), "{hits}");
}

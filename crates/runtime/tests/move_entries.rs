//! Moving an article to another project.

use crate::common::{Rail, Scratch};
use mcp::testing::{refused, said};
use serde_json::json;

/// An article moves, its document with it, and it answers under the number the
/// project it landed in gave it.
#[test]
fn an_article_moves_to_another_open_project() {
    let here = Scratch::new("move-article-here");
    let there = Scratch::new("move-article-there");
    let server = here.server();
    Rail::also(there.path());
    said(server.call(
        "article_add",
        json!({"title": "Findings", "text": "what A knows"}),
        Some(here.path()),
    ));

    let moved = said(server.call(
        "article_move",
        json!({"article": "Findings", "to_project": there.path()}),
        Some(here.path()),
    ));

    assert!(moved.contains("moved to"), "{moved}");
    assert_eq!(
        said(server.call(
            "article_read",
            json!({"article": "Findings"}),
            Some(there.path())
        )),
        "what A knows"
    );
    assert!(
        said(server.call("article_list", json!({}), Some(here.path()))).contains("no articles")
    );
}

/// A project cydonia does not have open is not somewhere to move an article.
#[test]
fn an_article_does_not_move_to_a_project_that_is_shut() {
    let here = Scratch::new("move-shut-here");
    let shut = Scratch::new("move-shut-there");
    let server = here.server();
    said(server.call(
        "article_add",
        json!({"title": "Findings", "text": "x"}),
        Some(here.path()),
    ));

    let why = refused(server.call(
        "article_move",
        json!({"article": "Findings", "to_project": shut.path()}),
        Some(here.path()),
    ));

    assert!(why.contains("does not have"), "{why}");
    assert_eq!(
        said(server.call(
            "article_read",
            json!({"article": "Findings"}),
            Some(here.path())
        )),
        "x"
    );
}

/// Moving an article to where it already is says so rather than shuffling it.
#[test]
fn an_article_does_not_move_to_its_own_project() {
    let here = Scratch::new("move-same");
    let server = here.server();
    said(server.call(
        "article_add",
        json!({"title": "Findings", "text": "x"}),
        Some(here.path()),
    ));

    let why = refused(server.call(
        "article_move",
        json!({"article": "Findings", "to_project": here.path()}),
        Some(here.path()),
    ));

    assert!(why.contains("already in"), "{why}");
}

// ── cards ────────────────────────────────────────────────────────

/// Several articles move in one call, each with its own number in the project
/// they land in. A title that names nothing refuses the whole call, so none of
/// them travels on a list with a typo in it.
#[test]
fn several_articles_move_to_another_project() {
    let here = Scratch::new("move-articles-here");
    let there = Scratch::new("move-articles-there");
    let server = here.server();
    Rail::also(there.path());
    for (title, text) in [("Findings", "what A knows"), ("Notes", "what B knows")] {
        said(server.call(
            "article_add",
            json!({"title": title, "text": text}),
            Some(here.path()),
        ));
    }

    // One of the two is not an article, so neither moves.
    let why = refused(server.call(
        "article_move",
        json!({"article": ["Findings", "Nothing"], "to_project": there.path()}),
        Some(here.path()),
    ));
    assert!(why.contains("Nothing"), "{why}");
    assert_eq!(
        said(server.call(
            "article_read",
            json!({"article": "Findings"}),
            Some(here.path())
        )),
        "what A knows"
    );

    let moved = said(server.call(
        "article_move",
        json!({"article": ["Findings", "Notes"], "to_project": there.path()}),
        Some(here.path()),
    ));

    assert!(moved.contains("Findings"), "{moved}");
    assert!(moved.contains("Notes"), "{moved}");
    assert_eq!(
        said(server.call(
            "article_read",
            json!({"article": "Notes"}),
            Some(there.path())
        )),
        "what B knows"
    );
    assert!(
        said(server.call("article_list", json!({}), Some(here.path()))).contains("no articles")
    );
}

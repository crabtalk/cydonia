mod common;

use artifact::project::{Project as _, fs};
use common::{Rail, Scratch, Served, refused, said, structured, with};
use futures::FutureExt as _;
use protocol::{
    article::{Edit, Event},
    articles::Handler as _,
    editors,
};
use serde_json::json;
use std::{
    path::Path,
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};

/// An article holding `text`, made through the tools; answers its id.
fn add(server: &Served, scratch: &Scratch, text: &str) -> String {
    let made = structured(server.call(
        "article_add",
        json!({ "title": "Notes", "text": text }),
        Some(scratch.path()),
    ));
    made["id"].as_str().expect("an id").to_owned()
}

/// What disk holds for article `id`, read without waiting on the writer.
fn on_disk(project: &Path, id: &str) -> String {
    fs::Project::new(project)
        .read_article(id)
        .unwrap_or_default()
}

/// A window's document: its markdown, at its revision.
struct Document {
    revision: u64,
    markdown: String,
}

/// Serve `editors` from a window holding `document`, making each change in it
/// as a window's document does.
fn window(document: Arc<Mutex<Document>>) {
    with(|runtime| {
        let controller = runtime.windows.attach();
        runtime
            .windows
            .serve::<editors::Service>(controller, move |request| {
                let document = document.clone();
                async move {
                    let editors::Request::edit { change, .. } = request else {
                        return Err("another call".to_owned());
                    };
                    let mut document = document.lock().unwrap();
                    let made = change
                        .edits(document.revision, &document.markdown)
                        .map(|edits| {
                            for edit in edits {
                                assert!(edit.apply(&mut document.markdown));
                            }
                            document.revision += 1;
                        });
                    Ok(editors::Response::edit(made))
                }
                .boxed()
            });
    });
}

#[test]
fn a_windows_edits_are_kept_in_step_and_written_once_they_pause() {
    let scratch = Scratch::new("article-pause");
    let server = scratch.server();
    let id = add(&server, &scratch, "one");
    let project = scratch.path().to_path_buf();
    with(|runtime| {
        let mut articles = runtime.articles();
        assert!(articles.open(project.clone(), id.clone(), 0, "one".into(), None));
        assert!(articles.edit(
            project.clone(),
            id.clone(),
            0,
            vec![Edit {
                range: 3..3,
                text: " two".into(),
            }]
        ));
        assert!(!articles.edit(
            project.clone(),
            id.clone(),
            0,
            vec![Edit {
                range: 0..0,
                text: "stale".into(),
            }]
        ));
        assert!(articles.edit(
            project.clone(),
            id.clone(),
            1,
            vec![Edit {
                range: 0..3,
                text: "zero".into(),
            }]
        ));
        assert_eq!(
            articles.read(project.clone(), id.clone()),
            Ok("zero two".to_owned())
        );
    });
    assert_eq!(on_disk(&project, &id), "one");
    let deadline = Instant::now() + Duration::from_secs(5);
    while on_disk(&project, &id) != "zero two" && Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(50));
        with(|runtime| runtime.poll());
    }
    assert_eq!(on_disk(&project, &id), "zero two");
}

#[test]
fn a_fetch_asked_after_a_pending_write_answers_with_the_written_text() {
    let scratch = Scratch::new("article-fetch");
    let server = scratch.server();
    let id = add(&server, &scratch, "one");
    let project = scratch.path().to_path_buf();
    let outbox = with(|runtime| {
        {
            let mut articles = runtime.articles();
            assert!(articles.open(project.clone(), id.clone(), 0, "one".into(), None));
            assert!(articles.edit(
                project.clone(),
                id.clone(),
                0,
                vec![Edit {
                    range: 3..3,
                    text: " two".into(),
                }]
            ));
            articles.close(project.clone(), id.clone());
            articles.fetch(project.clone(), id.clone(), 7);
        }
        runtime.settle_writes();
        runtime.take()
    });
    let answers: Vec<_> = outbox
        .articles
        .into_iter()
        .filter_map(|event| match event {
            Event::Fetched {
                ticket, markdown, ..
            } => Some((ticket, markdown)),
            _ => None,
        })
        .collect();
    assert_eq!(answers, vec![(7, Ok("one two".to_owned()))]);
}

#[test]
fn an_agents_write_between_a_fetch_and_the_open_reaches_the_window() {
    let scratch = Scratch::new("article-fetch-open");
    let server = scratch.server();
    let id = add(&server, &scratch, "one");
    let project = scratch.path().to_path_buf();
    with(|runtime| {
        runtime.articles().fetch(project.clone(), id.clone(), 1);
        runtime.settle_writes();
        runtime.take();
    });
    said(server.call(
        "article_rewrite",
        json!({ "article": id, "text": "two" }),
        Some(scratch.path()),
    ));
    with(|runtime| {
        let mut articles = runtime.articles();
        assert!(articles.open(
            project.clone(),
            id.clone(),
            0,
            "one".into(),
            Some("one".into())
        ));
        assert!(articles.edit(
            project.clone(),
            id.clone(),
            0,
            vec![Edit {
                range: 0..0,
                text: "zero ".into(),
            }]
        ));
    });
    let deadline = Instant::now() + Duration::from_secs(5);
    let change = loop {
        let edited = with(|runtime| runtime.take())
            .articles
            .into_iter()
            .find_map(|event| match event {
                Event::Edited { change, .. } => Some(change),
                _ => None,
            });
        if let Some(change) = edited {
            break change;
        }
        assert!(
            Instant::now() < deadline,
            "the window was not sent the change"
        );
        std::thread::sleep(Duration::from_millis(20));
    };
    let mut document = "zero one".to_owned();
    for edit in change.edits(1, &document).unwrap() {
        assert!(edit.apply(&mut document));
    }
    assert_eq!(document, "zero two");
}

#[test]
fn an_agents_edit_with_no_window_holding_the_article_writes_the_file() {
    let scratch = Scratch::new("article-agent-closed");
    let server = scratch.server();
    let id = add(&server, &scratch, "alpha beta");
    said(server.call(
        "article_edit",
        json!({ "article": id, "old_string": "beta", "new_string": "gamma" }),
        Some(scratch.path()),
    ));
    assert_eq!(scratch.store().read_article(&id).unwrap(), "alpha gamma");
    said(server.call(
        "article_rewrite",
        json!({ "article": id, "text": "delta" }),
        Some(scratch.path()),
    ));
    assert_eq!(scratch.store().read_article(&id).unwrap(), "delta");
}

#[test]
fn an_agents_edit_for_an_old_revision_lands_where_its_text_occurs_once() {
    let scratch = Scratch::new("article-agent-open");
    let server = scratch.server();
    let id = add(&server, &scratch, "alpha beta gamma");
    let project = scratch.path().to_path_buf();
    with(|runtime| {
        runtime.articles().open(
            project.clone(),
            id.clone(),
            0,
            "alpha beta gamma".into(),
            None,
        )
    });
    // The window has typed past what the runtime holds.
    let document = Arc::new(Mutex::new(Document {
        revision: 1,
        markdown: "alpha beta gamma delta".into(),
    }));
    window(document.clone());

    said(server.call(
        "article_edit",
        json!({ "article": id, "old_string": "beta", "new_string": "BETA" }),
        Some(scratch.path()),
    ));
    assert_eq!(document.lock().unwrap().markdown, "alpha BETA gamma delta");

    document.lock().unwrap().markdown = "alpha BETA gamma gamma delta".into();
    refused(server.call(
        "article_edit",
        json!({ "article": id, "old_string": "gamma", "new_string": "G" }),
        Some(scratch.path()),
    ));
    assert_eq!(
        document.lock().unwrap().markdown,
        "alpha BETA gamma gamma delta"
    );
}

#[test]
fn comments_properties_and_a_move_are_calls_on_the_service() {
    let scratch = Scratch::new("article-calls");
    let there = Scratch::new("article-calls-there");
    let server = scratch.server();
    Rail::also(there.path());
    let id = add(&server, &scratch, "a quoted passage");
    let project = scratch.path().to_path_buf();

    let comment = with(|runtime| {
        let mut articles = runtime.articles();
        assert!(
            articles
                .comment(
                    project.clone(),
                    id.clone(),
                    "absent".into(),
                    "x".into(),
                    None
                )
                .is_err()
        );
        let comment = articles
            .comment(
                project.clone(),
                id.clone(),
                "quoted".into(),
                "why?".into(),
                None,
            )
            .unwrap();
        articles
            .reply(project.clone(), id.clone(), comment, "because".into(), None)
            .unwrap();
        assert!(articles.rename(project.clone(), id.clone(), "Renamed".into()));
        assert!(articles.label(project.clone(), id.clone(), vec!["Q3".into()]));
        assert!(articles.archive(project.clone(), id.clone(), true));
        assert!(articles.set_full_width(project.clone(), id.clone(), Some(true)));
        comment
    });
    let store = scratch.store();
    let comments = store.comments(&id);
    assert_eq!(comments.comments.len(), 1);
    assert_eq!(comments.comments[0].id, comment);
    assert_eq!(comments.comments[0].quote, "quoted");
    assert_eq!(comments.comments[0].replies.len(), 1);
    let properties = store.properties(&id);
    assert_eq!(properties.title, "Renamed");
    assert_eq!(properties.labels, vec!["q3".to_owned()]);
    assert!(properties.archived);
    assert_eq!(properties.full_width, Some(true));

    let landed = with(|runtime| {
        runtime
            .articles()
            .move_to(project.clone(), id.clone(), there.path().to_path_buf())
    })
    .unwrap();
    assert!(scratch.store().article(&id).is_none());
    let moved = there.store().read_article(&landed.id).unwrap();
    assert_eq!(moved, "a quoted passage");
    assert_eq!(landed.properties.title, "Renamed");
}

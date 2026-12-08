use crate::common::{Rail, Scratch, Served, with};
use artifact::{
    article::comments::{Comment, Comments},
    project::{Project as _, fs},
};
use futures::FutureExt as _;
use mcp::testing::{refused, said, structured};
use protocol::{
    article::{Cover, Edit, Event},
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

    // A window holds it open and keeps typing while it moves.
    let to = there.path().to_path_buf();
    let typing = |at: usize, text: &str| {
        vec![Edit {
            range: at..at,
            text: text.into(),
        }]
    };
    with(|runtime| {
        runtime.take();
        let mut articles = runtime.articles();
        assert!(articles.open(
            project.clone(),
            id.clone(),
            0,
            "a quoted passage".into(),
            None
        ));
        assert!(articles.edit(project.clone(), id.clone(), 0, typing(16, ", before")));
        assert!(articles.move_to(project.clone(), id.clone(), to.clone()));
        assert!(articles.edit(project.clone(), id.clone(), 1, typing(24, ", during")));
    });
    let deadline = Instant::now() + Duration::from_secs(5);
    let mut events = Vec::new();
    let landed = loop {
        events.extend(with(|runtime| runtime.take().articles));
        let moved = events.iter().find_map(|event| match event {
            Event::Moved { landed, .. } => Some(landed.clone()),
            _ => None,
        });
        if let Some(moved) = moved {
            break moved.expect("the move landed");
        }
        assert!(Instant::now() < deadline, "the move was not answered");
        std::thread::sleep(Duration::from_millis(20));
    };
    assert!(
        !events
            .iter()
            .any(|event| matches!(event, Event::Removed { .. }))
    );
    let at = |wanted: fn(&Event) -> bool| events.iter().position(wanted);
    assert!(
        at(|event| matches!(event, Event::Changed { .. }))
            < at(|event| matches!(event, Event::Moved { .. }))
    );
    let listed = events.iter().find_map(|event| match event {
        Event::Changed { article, .. } if article.id == landed => Some(article),
        _ => None,
    });
    assert_eq!(
        listed.expect("listed where it landed").properties.title,
        "Renamed"
    );
    // Written where it was before it moved, and carried with it; the edit
    // made meanwhile waits for its pause.
    assert_eq!(on_disk(&to, &landed), "a quoted passage, before");
    assert!(fs::Project::new(scratch.path()).article(&id).is_none());

    // The copy is held where it landed, and the window's calls still in
    // flight under the id it had reach it too.
    with(|runtime| {
        let mut articles = runtime.articles();
        assert_eq!(
            articles.read(to.clone(), landed.clone()).unwrap(),
            "a quoted passage, before, during"
        );
        assert!(articles.edit(project.clone(), id.clone(), 2, typing(32, ", sent")));
        assert!(articles.save_comments(project.clone(), id.clone(), Comments::default()));
        assert!(articles.edit(to.clone(), landed.clone(), 3, typing(38, ", after")));
    });
    with(|runtime| runtime.settle_writes());
    assert_eq!(
        on_disk(&to, &landed),
        "a quoted passage, before, during, sent, after"
    );
    assert!(scratch.store().article(&id).is_none());
}

#[test]
fn comments_saved_before_the_file_is_read_land_once_it_is() {
    let scratch = Scratch::new("article-comments-early");
    let server = scratch.server();
    let id = add(&server, &scratch, "a quoted passage");
    let project = scratch.path().to_path_buf();
    let filed = with(|runtime| {
        runtime
            .articles()
            .comment(
                project.clone(),
                id.clone(),
                "quoted".into(),
                "theirs".into(),
                None,
            )
            .unwrap()
    });
    let ours = with(|runtime| {
        let mut articles = runtime.articles();
        assert!(articles.open(
            project.clone(),
            id.clone(),
            0,
            "a quoted passage".into(),
            None
        ));
        let mut comments = Comments::default();
        let ours = comments.fresh_id(filed + 1);
        comments.comments.push(Comment::new(
            ours,
            "a quoted passage",
            0..1,
            "ours".into(),
            None,
        ));
        assert!(articles.save_comments(project.clone(), id.clone(), comments));
        ours
    });
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        with(|runtime| {
            runtime.settle_writes();
            runtime.take();
        });
        let ids: Vec<u64> = scratch
            .store()
            .comments(&id)
            .comments
            .iter()
            .map(|comment| comment.id)
            .collect();
        if ids.contains(&ours) {
            assert!(ids.contains(&filed), "{ids:?}");
            break;
        }
        assert!(Instant::now() < deadline, "the saved comments did not land");
        std::thread::sleep(Duration::from_millis(20));
    }
}

#[test]
fn a_cover_and_a_removal_asked_during_a_move_act_where_the_article_landed() {
    let scratch = Scratch::new("article-move-later");
    let there = Scratch::new("article-move-later-there");
    let server = scratch.server();
    Rail::also(there.path());
    let covered = add(&server, &scratch, "covered");
    let removed = add(&server, &scratch, "removed");
    let (project, to) = (scratch.path().to_path_buf(), there.path().to_path_buf());

    let events = with(|runtime| {
        runtime.take();
        {
            let mut articles = runtime.articles();
            assert!(articles.move_to(project.clone(), covered.clone(), to.clone()));
            assert!(articles.set_cover(
                project.clone(),
                covered.clone(),
                Some(Cover::Drawn {
                    stem: 1,
                    svg: "<svg/>".into(),
                })
            ));
            assert!(articles.move_to(project.clone(), removed.clone(), to.clone()));
            assert!(articles.remove(project.clone(), removed.clone()));
        }
        runtime.settle_writes();
        runtime.take().articles
    });

    let moved = |article: &str| {
        events.iter().find_map(|event| match event {
            Event::Moved {
                article: moved,
                landed,
                ..
            } if moved == article => Some(landed.clone()),
            _ => None,
        })
    };
    let landed = moved(&covered).expect("the move was answered").unwrap();
    let cover = events
        .iter()
        .find_map(|event| match event {
            Event::Covered { cover, .. } => Some(cover.clone()),
            _ => None,
        })
        .expect("the cover was answered")
        .unwrap()
        .expect("a cover");
    let dir = fs::Project::new(&to)
        .article_file(&landed)
        .unwrap()
        .parent()
        .unwrap()
        .to_path_buf();
    assert!(cover.starts_with(&dir) && cover.is_file());
    let listed = with(|runtime| runtime.articles().list(to.clone())).unwrap();
    let held = listed.iter().find(|held| held.id == landed).unwrap();
    assert!(held.cover.is_some());
    assert!(fs::Project::new(&project).article(&covered).is_none());

    assert!(moved(&removed).expect("the move was answered").is_err());
    assert!(
        events
            .iter()
            .any(|event| matches!(event, Event::Removed { article, .. } if *article == removed))
    );
    assert!(fs::Project::new(&project).article(&removed).is_none());
    assert!(
        fs::Project::new(&to)
            .articles()
            .iter()
            .all(|article| article.id == landed)
    );
}

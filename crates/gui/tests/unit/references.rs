//! Part of an article a reference names, as the blocks its editor numbers,
//! the card a handle names, and the entry a number names.

use crate::{
    model::{
        article::Disk,
        host::Host,
        project::{Machine, Project},
        settings::Settings,
        state::State,
        workspace::{
            Showing, Workspace,
            references::{Part, card, passage},
        },
    },
    view::kit::link::mention,
};
use artifact::{
    kind::Kind,
    project::{Project as _, fs},
    reference::{Span, Within},
    session::number::Number,
    table::{ColType, Column},
    testing::Scratch,
};
use bezel::gpui::{self, AppContext as _};
use futures::FutureExt as _;
use protocol::{agent::Identity, tables::Handler as _};
use std::rc::Rc;

const TEXT: &str = "# Guide\n\nIntro.\n\n## Set up\n\nStep one.\n\n- a\n- b\n\n## Use\n\nGo.\n";

fn disk() -> Rc<Disk> {
    Rc::new(Disk {
        text: TEXT.to_owned(),
        blocks: markdown::parse_ranges(TEXT).block_ranges,
    })
}

#[test]
fn a_heading_covers_its_section_blocks() {
    let found = passage(disk(), Within::Heading("set-up"), "#1#set-up")
        .ok()
        .unwrap();
    assert_eq!(found.blocks, 2..6);
    assert_eq!(found.label, "Set up");
    assert_eq!(found.markdown(), "## Set up\n\nStep one.\n\n- a\n- b\n\n");
}

#[test]
fn lines_cover_every_block_they_touch() {
    let span = Span { from: 3, to: 7 };
    let found = passage(disk(), Within::Span(span), "#1:3-7").ok().unwrap();
    assert_eq!(found.blocks, 1..4);
    assert_eq!(found.label, "lines 3-7");
    let one = Span { from: 10, to: 10 };
    let found = passage(disk(), Within::Span(one), "#1:10").ok().unwrap();
    assert_eq!(found.blocks, 5..6);
    assert_eq!(found.label, "line 10");
}

#[test]
fn a_part_the_article_lacks_is_refused() {
    assert!(passage(disk(), Within::Heading("gone"), "#1#gone").is_err());
    let past = Span { from: 99, to: 99 };
    assert!(passage(disk(), Within::Span(past), "#1:99").is_err());
}

#[gpui::test]
fn a_handle_names_its_card_on_the_keyed_board(cx: &mut gpui::TestAppContext) {
    let scratch = Scratch::new("references");
    let dir = scratch.path().to_path_buf();
    let store = fs::Project::new(&dir);
    let mut board = store
        .create_board("Work", "DEV", artifact::board::View::Lanes)
        .unwrap();
    let column = board.add_column("Todo").id.clone();
    board.add_card(&column, "First".into()).unwrap();
    let second = board.add_card(&column, "Second".into()).unwrap().clone();
    store.save_board(&mut board).unwrap();
    let handle = second.handle.unwrap();
    let workspace = cx.new(|cx| Workspace::new(Settings::default(), State::default(), cx));
    workspace.update(cx, |workspace, cx| {
        workspace.open_project(dir.clone(), cx);
        let project = &workspace.projects[0];
        let found = card(project, "dev", handle, "dev-2", cx).ok().unwrap();
        let Some(Part::Card(named)) = found.part else {
            panic!("not a card");
        };
        assert_eq!(named.id, second.id);
        assert_eq!(named.handle, format!("DEV-{handle}"));
        assert!(card(project, "DEV", 99, "DEV-99", cx).is_err());
        assert!(card(project, "ROAD", handle, "ROAD-2", cx).is_err());
    });
}

#[gpui::test]
fn a_table_mention_resolves_to_its_entry(cx: &mut gpui::TestAppContext) {
    cx.update(|cx| {
        let scratch = Scratch::new("references-table");
        let dir = scratch.path().to_path_buf();
        let column = Column {
            name: "Name".to_owned(),
            kind: ColType::Text,
        };
        let workspace = cx.new(|cx| Workspace::new(Settings::default(), State::default(), cx));
        let table = Host::local(cx, |runtime| {
            runtime
                .tables()
                .create_table(dir.clone(), "Prices".into(), None, vec![column])
        })
        .unwrap();
        let number = table.number.unwrap();
        workspace.update(cx, |workspace, cx| {
            let project = Project::new(
                workspace.intern(crate::model::project::Machine::Local, &dir),
                crate::model::project::Machine::Local,
                protocol::project::Project::new(dir.clone()),
            );
            let id = project.id;
            workspace.projects.push(project);
            workspace.list_tables(id, cx);
            workspace.active = Some(0);
            let entries = mention::read(workspace, cx);
            cx.set_global(entries);

            for query in ["Prices".to_owned(), number.to_string()] {
                let matches = mention::source(&query, cx);
                assert_eq!(matches.len(), 1);
                assert_eq!(matches[0].label.as_ref(), "Prices");
                let editor::MentionInsertion::Chip(url) = &matches[0].insertion else {
                    unreachable!("kept above");
                };
                let resolved = workspace.resolve(url, cx).unwrap();
                assert_eq!(resolved.project, id);
                assert_eq!(resolved.showing, Showing::Table(table.key.clone()));
                assert_eq!(resolved.title, "Prices");
            }
            assert!(workspace.resolve(&format!("#{}", number + 1), cx).is_err());
        });
        let _ = std::fs::remove_dir_all(&dir);
    });
}

#[gpui::test]
fn entry_links_round_trip_for_articles_boards_and_canvases(cx: &mut gpui::TestAppContext) {
    cx.update(|cx| {
        let scratch = Scratch::new("entry-links");
        let dir = scratch.path().to_path_buf();
        let store = fs::Project::new(&dir);
        store.create_article("# Guide").unwrap();
        store
            .create_board("Work", "DEV", artifact::board::View::Lanes)
            .unwrap();
        store
            .create_canvas("Map", &canvas::Canvas::default())
            .unwrap();
        let workspace = cx.new(|cx| Workspace::new(Settings::default(), State::default(), cx));
        workspace.update(cx, |workspace, cx| {
            workspace.open_project(dir.clone(), cx);
            let project = &workspace.projects[0];
            let id = project.id;
            let entries = [Kind::Article, Kind::Board, Kind::Canvas]
                .into_iter()
                .flat_map(|kind| project.every(kind, cx))
                .map(|facts| facts.showing)
                .collect::<Vec<_>>();
            assert_eq!(entries.len(), 3);
            for showing in entries {
                let url = workspace.link_of(id, &showing, cx).unwrap();
                let resolved = workspace.resolve(&url, cx).unwrap();
                assert_eq!(resolved.project, id);
                assert_eq!(resolved.showing, showing);
            }
        });
        std::fs::remove_dir_all(dir).unwrap();
    });
}

/// An agent whose handle is changed is found by both handles, and so are its
/// sessions. A handle another agent holds is refused, leaving its own.
#[gpui::test]
fn an_agent_is_named_by_the_handle_it_had(cx: &mut gpui::TestAppContext) {
    let scratch = Scratch::config_home("former-handle");
    let dir = scratch.project("one");
    let workspace = cx.new(|cx| Workspace::new(Settings::default(), State::default(), cx));
    workspace.update(cx, |workspace, cx| {
        let mut keep = |name: &str, cx: &mut _| {
            let identity = Identity::new(name, dir.clone(), "test", Default::default());
            workspace
                .create_identity(Machine::Local, identity, cx)
                .now_or_never()
                .unwrap()
                .unwrap()
        };
        let (id, _) = (keep("Alice", cx), keep("Bob", cx));
        let store = fs::Project::new(&dir);
        let record = serde_json::from_value(serde_json::json!({
            "id": store.create_session().unwrap(), "agent": "test", "title": "t",
            "name": null, "updated": 0, "items": [], "identity": id,
        }))
        .unwrap();
        store.save_session(&record).unwrap();
        workspace.open_project(dir.clone(), cx);

        let mut renamed = workspace.identity(&id).unwrap().clone();
        renamed.handle = "bob".to_owned();
        let mut update = |workspace: &mut Workspace, identity: Identity| {
            workspace
                .update_identity(Machine::Local, identity, cx)
                .now_or_never()
                .unwrap()
        };
        assert!(update(workspace, renamed.clone()).is_err());
        assert_eq!(workspace.identity(&id).unwrap().handle, "alice");
        renamed.handle = "ally".to_owned();
        update(workspace, renamed).unwrap();

        for handle in ["@alice", "@ally"] {
            assert_eq!(workspace.agent_named(handle).unwrap().1.id, id);
            let session = workspace.resolve(&format!("{handle}#1"), cx).ok().unwrap();
            assert_eq!(session.number, Number::agent("ally", 1));
        }
    });
}

/// `@crab#11` lists the session of that number first, whichever open project
/// its agent works in, and an archived one for its exact number alone.
#[gpui::test]
fn an_agents_sessions_are_listed_by_number(cx: &mut gpui::TestAppContext) {
    let scratch = Scratch::config_home("session-mentions");
    let (here, there) = (scratch.project("one"), scratch.project("two"));
    let workspace = cx.new(|cx| Workspace::new(Settings::default(), State::default(), cx));
    workspace.update(cx, |workspace, cx| {
        let identity = Identity::new("Crab", there.clone(), "test", Default::default());
        let id = workspace
            .create_identity(Machine::Local, identity, cx)
            .now_or_never()
            .unwrap()
            .unwrap();
        let store = fs::Project::new(&there);
        for n in 1..=11 {
            let session = store.create_session().unwrap();
            store.number_agent_session("crab", &session).unwrap();
            let record = serde_json::from_value(serde_json::json!({
                "id": session, "agent": "test", "title": "t",
                "name": null, "updated": n, "items": [], "identity": id, "closed": n == 2,
            }))
            .unwrap();
            store.save_session(&record).unwrap();
        }
        workspace.open_project(there.clone(), cx);
        workspace.open_project(here.clone(), cx);
        workspace.active = workspace.projects.iter().position(|open| open.path == here);
        assert!(workspace.active.is_some());
    });
    cx.update(|cx| {
        Workspace::install(&workspace, cx);
        let listed = |query: &str| -> Vec<String> {
            mention::source(query, cx)
                .into_iter()
                .map(|row| match row.insertion {
                    editor::MentionInsertion::Chip(url) => url,
                    editor::MentionInsertion::Text(text) => text,
                })
                .collect()
        };
        let link = |n: u64| Number::agent("crab", n).reference(Some("two"), None).link();
        assert_eq!(listed("crab#11"), [link(11)]);
        assert_eq!(listed("two@crab#11"), [link(11)]);
        assert!(listed("one@crab#11").is_empty());
        assert_eq!(listed("crab#1")[0], link(1));
        assert_eq!(listed("crab#1").len(), 3);
        assert_eq!(listed("crab#2"), [link(2)]);
        assert_eq!(listed("crab#").len(), 10);
    });
}

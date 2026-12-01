//! Part of an article a reference names, as the blocks its editor numbers,
//! the card a handle names, and the entry a number names.

use crate::{
    data::{ColType, Column, Data, Home},
    model::{
        article::Disk,
        project::{Project, ProjectIds},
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
};
use bezel::gpui::{self, AppContext as _};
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
    cx.update(|cx| {
        crate::model::host::Host::install(runtime::Runtime::load(), cx);
        let dir = std::env::temp_dir().join(format!("cydonia-references-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let store = fs::Project::new(&dir);
        let mut board = store
            .create_board("Work", "DEV", artifact::board::View::Lanes)
            .unwrap();
        let column = board.add_column("Todo").id.clone();
        board.add_card(&column, "First".into()).unwrap();
        let second = board.add_card(&column, "Second".into()).unwrap().clone();
        store.save_board(&mut board).unwrap();
        let handle = second.handle.unwrap();
        let project = Project::new(
            ProjectIds::default().intern(&dir),
            protocol::project::Project::new(dir.clone()),
            artifact::project::fs::Project::new(&dir),
            cx,
        );

        let found = card(&project, "dev", handle, "dev-2", cx).ok().unwrap();
        let Some(Part::Card(named)) = found.part else {
            panic!("not a card");
        };
        assert_eq!(named.id, second.id);
        assert_eq!(named.handle, format!("DEV-{handle}"));
        assert!(card(&project, "DEV", 99, "DEV-99", cx).is_err());
        assert!(card(&project, "ROAD", handle, "ROAD-2", cx).is_err());
        let _ = std::fs::remove_dir_all(&dir);
    });
}

#[gpui::test]
fn a_table_mention_resolves_to_its_entry(cx: &mut gpui::TestAppContext) {
    cx.update(|cx| {
        let dir =
            std::env::temp_dir().join(format!("cydonia-references-table-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let column = Column {
            name: "Name".to_owned(),
            kind: ColType::Text,
        };
        let table = Data::open(&Home::Project(dir.clone()))
            .unwrap()
            .create("Prices", None, &[column], None)
            .unwrap();
        let number = table.number.unwrap();
        let workspace = cx.new(|cx| Workspace::new(Settings::default(), State::default(), cx));
        workspace.update(cx, |workspace, cx| {
            let project = Project::new(
                workspace.intern(&dir),
                protocol::project::Project::new(dir.clone()),
                artifact::project::fs::Project::new(&dir),
                cx,
            );
            let id = project.id;
            workspace.projects.push(project);
            workspace.active = Some(0);
            let entries = mention::read(workspace, cx);
            cx.set_global(entries);

            for query in ["Prices".to_owned(), format!("#{number}")] {
                let matches = mention::source(&query, cx);
                assert_eq!(matches.len(), 1);
                assert_eq!(matches[0].label.as_ref(), "Prices");
                let resolved = workspace.resolve(&matches[0].url, cx).unwrap();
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
        let dir = std::env::temp_dir().join(format!("cydonia-entry-links-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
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
            let project = Project::new(
                workspace.intern(&dir),
                protocol::project::Project::new(dir.clone()),
                artifact::project::fs::Project::new(&dir),
                cx,
            );
            let id = project.id;
            let entries = [Kind::Article, Kind::Board, Kind::Canvas]
                .into_iter()
                .flat_map(|kind| project.every(kind, cx))
                .map(|facts| facts.showing)
                .collect::<Vec<_>>();
            assert_eq!(entries.len(), 3);
            workspace.projects.push(project);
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

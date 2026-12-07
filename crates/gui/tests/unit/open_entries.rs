//! Opening an entry while an arrangement is up: the window leaves the space
//! and lands on what was picked.
//!
//! The pane a space leaves behind is the one it was focused on, and the pane
//! kind is written through `leaf_mut` — an index into the leaves that
//! `sync_leaves` is about to rewrite. These run that reconciliation by hand,
//! the way a frame would.

use super::*;
use crate::{
    model::{
        project::Machine,
        settings::Settings,
        state,
        workspace::{Opening, Showing, Slot, Workspace},
    },
    view::{
        sidebar::{self, Row},
        window::root::NewSession,
    },
};
use artifact::{kind::Kind, space::Side, testing::Scratch};
use bezel::{
    gpui,
    ui::surface::{Backdrop, BackdropKind},
};
use runtime::identity::Identity;

#[gpui::test]
fn a_selected_light_sidebar_row_paints_its_fill_inside_the_row(cx: &mut gpui::TestAppContext) {
    struct SelectedRow;
    impl gpui::Render for SelectedRow {
        fn render(
            &mut self,
            window: &mut gpui::Window,
            cx: &mut gpui::Context<Self>,
        ) -> impl gpui::IntoElement {
            window.native_surfaces.materials = true;
            // In a column, as the sidebar holds it: a window's root is sized to
            // the window whatever its margins.
            gpui::div().size_full().child(sidebar::row(
                "selected-row",
                "test-row",
                bezel::theme::Selection::Emphasized,
                false,
                0,
                8.,
                Theme::of(cx),
            ))
        }
    }

    cx.update(|cx| {
        Theme::install_custom(
            Theme {
                glass: true,
                ..Theme::light()
            },
            cx,
        )
    });
    let window = cx.add_window(|_, _| SelectedRow);
    let mut visual = gpui::VisualTestContext::from_window(window.into(), cx);
    visual.simulate_resize(gpui::size(gpui::px(300.), gpui::px(80.)));
    visual.run_until_parked();
    // On glass the selection is the platform's material rather than a fill:
    // one backdrop, the row's, painted whole inside the clip it sits in.
    visual.update(|window, _| {
        let backdrops = Backdrop::painted(window);
        let [row] = backdrops.as_slice() else {
            panic!("one backdrop, the selected row's: {backdrops:?}");
        };
        assert!(matches!(row.kind, BackdropKind::Native(_)), "{row:?}");
        assert_eq!(row.clip.intersect(&row.bounds), row.bounds, "{row:?}");
    });
}

#[gpui::test]
fn expanded_sidebar_grows_only_when_an_entry_has_details(cx: &mut gpui::TestAppContext) {
    let scratch = Scratch::config_home("sidebar-details");
    cx.update(|cx| Theme::install(bezel::theme::Appearance::Light, cx));
    let window = cx.add_window(|window, cx| {
        let mut settings = Settings::default();
        settings.appearance.extended_sidebar = true;
        Cydonia::new(settings, state::State::default(), window, cx)
    });
    let (board, row) = window
        .update(cx, |root, _, cx| {
            root.workspace.update(cx, |workspace, cx| {
                workspace.open_project(scratch.project("one"), cx);
                workspace
                    .new_board(0, "Board".into(), "DEV", cx)
                    .now_or_never()
                    .unwrap()
                    .unwrap();
                let project = &workspace.projects[0];
                let held = &project.boards[0];
                let row = Row::Entry {
                    project: project.id,
                    showing: Showing::Board(held.id.clone()),
                };
                (held.board.clone(), row)
            })
        })
        .unwrap();
    let mut visual = gpui::VisualTestContext::from_window(window.into(), cx);
    visual.simulate_resize(gpui::size(gpui::px(960.), gpui::px(720.)));
    let row: &'static str = format!("sidebar-row-{}", sidebar::key_of(&row)).leak();
    visual.run_until_parked();
    let height =
        |visual: &mut gpui::VisualTestContext| visual.debug_bounds(row).unwrap().size.height;
    assert_eq!(height(&mut visual), gpui::px(sidebar::ROW_HEIGHT));

    visual.update(|_, cx| {
        board.update(cx, |board, cx| {
            board.description = "A useful preview".into();
            cx.notify();
        });
    });
    visual.run_until_parked();
    assert!(height(&mut visual) > gpui::px(sidebar::ROW_HEIGHT));

    visual.update(|_, cx| {
        board.update(cx, |board, cx| {
            board.description.clear();
            cx.notify();
        });
    });
    visual.run_until_parked();
    assert_eq!(height(&mut visual), gpui::px(sidebar::ROW_HEIGHT));

    visual.update(|_, cx| {
        board.update(cx, |board, cx| {
            board.labels.push("Work".into());
            cx.notify();
        });
    });
    visual.run_until_parked();
    assert!(height(&mut visual) > gpui::px(sidebar::ROW_HEIGHT));
}

/// Picking a board no pane is on leaves the arrangement and shows it, from
/// whichever pane the focus was in.
#[gpui::test]
fn opening_an_entry_outside_the_space_lands_on_it(cx: &mut gpui::TestAppContext) {
    let scratch = Scratch::config_home("outside");
    cx.update(|cx| Theme::install(bezel::theme::Appearance::Light, cx));
    let window = cx.add_window(|window, cx| {
        Cydonia::new(Settings::default(), state::State::default(), window, cx)
    });

    window
        .update(cx, |root, window, cx| {
            let (a, b) = root.workspace.update(cx, |workspace, cx| {
                workspace.open_project(scratch.project("one"), cx);
                // Newest first, so the third made is board 0 and the first
                // made is board 2.
                workspace.new_board(0, "First".into(), "ONE", cx).detach();
                workspace.new_board(0, "Second".into(), "TWO", cx).detach();
                workspace.new_board(0, "Third".into(), "THR", cx).detach();
                (
                    workspace.board_member(0, 0).expect("a member"),
                    workspace.board_member(0, 1).expect("a member"),
                )
            });
            root.workspace.update(cx, |workspace, cx| {
                workspace.arrange(&a, &b, Side::Right, cx)
            });
            // The frame the arrangement would have been drawn in.
            root.sync_leaves(window, cx);
            assert_eq!(root.leaves.len(), 2, "a pane each");
            // Focused on the second pane, which is the case the fix is about:
            // the pane kind is written through `leaf_mut`.
            root.focus_pane(&b, window, cx);
            assert_eq!(root.focused, 1);

            // The board no pane is on.
            root.open_board(0, 2, Opening::Preview, window, cx);

            assert!(
                root.workspace.read(cx).active_space().is_none(),
                "the space is left"
            );
            // And the frame after it.
            root.sync_leaves(window, cx);
            assert_eq!(root.leaves.len(), 1, "one pane");
            assert_eq!(root.showing(cx), Some(Kind::Board));
            assert_eq!(
                root.workspace
                    .read(cx)
                    .active_project()
                    .and_then(|open| open.board),
                Some(2),
                "on the board that was picked"
            );
        })
        .unwrap();
}

/// Newly created entries join the focused stack without adding strip tabs.
#[gpui::test]
fn making_entries_inside_a_space_lands_in_the_focused_pane(cx: &mut gpui::TestAppContext) {
    let scratch = Scratch::config_home("making");
    cx.update(|cx| {
        Theme::install(bezel::theme::Appearance::Light, cx);
    });
    let window = cx.add_window(|window, cx| {
        Cydonia::new(Settings::default(), state::State::default(), window, cx)
    });

    window
        .update(cx, |root, window, cx| {
            let (a, b) = root.workspace.update(cx, |workspace, cx| {
                workspace.open_project(scratch.project("one"), cx);
                workspace.new_board(0, "First".into(), "ONE", cx).detach();
                workspace.new_board(0, "Second".into(), "TWO", cx).detach();
                (
                    workspace.board_member(0, 0).expect("a member"),
                    workspace.board_member(0, 1).expect("a member"),
                )
            });
            root.workspace.update(cx, |workspace, cx| {
                workspace.arrange(&a, &b, Side::Right, cx)
            });
            root.sync_leaves(window, cx);
            root.focus_pane(&b, window, cx);

            root.workspace.update(cx, |workspace, _| {
                workspace.settings.features.tables = true;
                workspace.settings.features.canvases = true;
            });
            let strip = root.workspace.read(cx).strip().to_vec();
            for kind in [Kind::Article, Kind::Table, Kind::Canvas, Kind::Design] {
                match kind {
                    Kind::Article => root.new_article(0, window, cx),
                    Kind::Table => root.new_table(0, window, cx),
                    Kind::Canvas => root.new_canvas(0, window, cx),
                    Kind::Design => root.new_design(0, window, cx),
                    _ => unreachable!(),
                }
                assert!(root.workspace.read(cx).active_space().is_some());
                assert_eq!(root.workspace.read(cx).strip(), strip);
                root.sync_leaves(window, cx);
                assert_eq!(root.showing(cx), Some(kind));
                let member = root.focused_entry(cx).expect("focused entry");
                let stack = root.workspace.read(cx).stack_of(&member);
                assert!(stack.contains(&b));
                assert!(!stack.contains(&a));
            }
        })
        .unwrap();
}

#[gpui::test]
fn making_entries_outside_a_space_opens_strip_tabs(cx: &mut gpui::TestAppContext) {
    let scratch = Scratch::config_home("making-outside");
    cx.update(|cx| Theme::install(bezel::theme::Appearance::Light, cx));
    let window = cx.add_window(|window, cx| {
        Cydonia::new(Settings::default(), state::State::default(), window, cx)
    });
    window
        .update(cx, |root, window, cx| {
            root.workspace.update(cx, |workspace, cx| {
                workspace.settings.features.tables = true;
                workspace.settings.features.canvases = true;
                workspace.open_project(scratch.project("one"), cx);
            });
            for kind in [Kind::Article, Kind::Table, Kind::Canvas, Kind::Design] {
                let before = root.workspace.read(cx).strip().len();
                match kind {
                    Kind::Article => root.new_article(0, window, cx),
                    Kind::Table => root.new_table(0, window, cx),
                    Kind::Canvas => root.new_canvas(0, window, cx),
                    Kind::Design => root.new_design(0, window, cx),
                    _ => unreachable!(),
                }
                root.sync_leaves(window, cx);
                assert!(root.workspace.read(cx).active_space().is_none());
                assert_eq!(root.workspace.read(cx).strip().len(), before + 1);
                assert_eq!(root.showing(cx), Some(kind));
            }
        })
        .unwrap();
}

/// A new session started inside a space stays in it, in front of the focused
/// pane's stack, though it has no file yet to be named in the arrangement by.
#[gpui::test]
fn starting_a_session_inside_a_space_lands_in_the_focused_pane(cx: &mut gpui::TestAppContext) {
    let scratch = Scratch::config_home("session");
    cx.update(|cx| Theme::install(bezel::theme::Appearance::Light, cx));
    let window = cx.add_window(|window, cx| {
        Cydonia::new(Settings::default(), state::State::default(), window, cx)
    });

    window
        .update(cx, |root, window, cx| {
            let (a, b) = root.workspace.update(cx, |workspace, cx| {
                workspace.settings.features.sessions = true;
                workspace.install_agents(
                    vec![protocol::agent::Agent {
                        name: "test".into(),
                        id: Some("test-acp".into()),
                        command: String::new(),
                        args: vec![],
                        env: Default::default(),
                    }],
                    cx,
                );
                workspace.open_project(scratch.project("one"), cx);
                let identity = Identity::new(
                    "Alice",
                    scratch.project("one"),
                    "test-acp",
                    Default::default(),
                );
                workspace.create_identity(identity, cx).expect("kept");
                workspace.new_board(0, "First".into(), "ONE", cx).detach();
                workspace.new_board(0, "Second".into(), "TWO", cx).detach();
                (
                    workspace.board_member(0, 0).expect("a member"),
                    workspace.board_member(0, 1).expect("a member"),
                )
            });
            root.workspace.update(cx, |workspace, cx| {
                workspace.arrange(&a, &b, Side::Right, cx)
            });
            root.sync_leaves(window, cx);
            root.focus_pane(&b, window, cx);

            root.new_session_action(&NewSession, window, cx);

            assert!(
                root.workspace.read(cx).active_space().is_some(),
                "the space stays"
            );
            root.sync_leaves(window, cx);
            assert_eq!(root.showing(cx), Some(Kind::Session));
            let session = root.focused_entry(cx).expect("a focused pane");
            let stack = root.workspace.read(cx).stack_of(&session);
            assert!(stack.contains(&b), "stacked over the focused pane");
            assert!(!stack.contains(&a), "not over the other one");
        })
        .unwrap();
}

/// Picking an entry a space holds goes to that space's pane, from a window
/// that is not in the space at all.
///
/// The gesture means one thing wherever it is made: the sidebar lists an entry
/// under the space holding it or under its project, never both, and that one
/// place is what opening it goes to — see [`Cydonia::enter_member`].
#[gpui::test]
fn opening_an_entry_a_space_holds_enters_the_space(cx: &mut gpui::TestAppContext) {
    let scratch = Scratch::config_home("enter");
    cx.update(|cx| Theme::install(bezel::theme::Appearance::Light, cx));
    let window = cx.add_window(|window, cx| {
        Cydonia::new(Settings::default(), state::State::default(), window, cx)
    });

    window
        .update(cx, |root, window, cx| {
            // Newest first, so the third made is board 0 and the first is 2.
            let (a, b) = root.workspace.update(cx, |workspace, cx| {
                workspace.open_project(scratch.project("one"), cx);
                workspace.new_board(0, "First".into(), "ONE", cx).detach();
                workspace.new_board(0, "Second".into(), "TWO", cx).detach();
                workspace.new_board(0, "Third".into(), "THR", cx).detach();
                (
                    workspace.board_member(0, 0).expect("a member"),
                    workspace.board_member(0, 1).expect("a member"),
                )
            });
            root.workspace.update(cx, |workspace, cx| {
                workspace.arrange(&a, &b, Side::Right, cx)
            });
            root.sync_leaves(window, cx);

            // Out of the space, onto a board no space holds.
            root.open_board(0, 2, Opening::Preview, window, cx);
            root.sync_leaves(window, cx);
            assert!(root.workspace.read(cx).active_space().is_none(), "left it");

            // And back to one the space does hold, from outside it.
            root.open_board(0, 1, Opening::Preview, window, cx);
            root.sync_leaves(window, cx);
            assert_eq!(
                Some(&root.leaf().unwrap().read(cx).entry),
                Some(&b),
                "the second pane, which is the one picked"
            );

            // Out again, and back onto the *first* pane this time: a miss in
            // `focus_pane` clamps to the last leaf, so picking the last pane
            // cannot tell a hit from a miss.
            root.open_board(0, 2, Opening::Preview, window, cx);
            root.sync_leaves(window, cx);
            root.open_board(0, 0, Opening::Preview, window, cx);

            assert!(
                root.workspace.read(cx).active_space().is_some(),
                "the arrangement holding it is what opening it opens"
            );
            root.sync_leaves(window, cx);
            assert_eq!(root.panes.len(), 2, "arranged, not alone");
            assert_eq!(
                Some(&root.leaf().unwrap().read(cx).entry),
                Some(&a),
                "focused on the pane that was picked"
            );
        })
        .unwrap();
}

/// A session pane does not pull the focus to itself as the frame syncs.
///
/// `sync_composer` writes the draft into every pane's composer, which the
/// field reports as a change and the composer as a draft. Moving the focus on
/// that put it on the last session in the arrangement — whatever pane was
/// picked — because the sync runs over the leaves in order.
#[gpui::test]
fn syncing_the_composers_leaves_the_focus_where_it_was(cx: &mut gpui::TestAppContext) {
    let scratch = Scratch::config_home("sync-composer");
    cx.update(|cx| Theme::install(bezel::theme::Appearance::Light, cx));
    let mut settings = Settings::default();
    settings.features.sessions = true;
    let window =
        cx.add_window(|window, cx| Cydonia::new(settings, state::State::default(), window, cx));

    let board = window
        .update(cx, |root, window, cx| {
            let (board, session) = root.workspace.update(cx, |workspace, cx| {
                workspace.open_project(scratch.project("one"), cx);
                workspace.new_board(0, "First".into(), "ONE", cx).detach();
                let board = workspace.board_member(0, 0).expect("a member");

                let path = workspace.projects[0].path.clone();
                let chat = crate::model::project::HeldSession::restore(
                    path,
                    protocol::agent::Agent {
                        name: "test".into(),
                        id: None,
                        command: String::new(),
                        args: Vec::new(),
                        env: Default::default(),
                    },
                    Ok(serde_json::from_value(serde_json::json!({
                        "id": "test", "agent": "test", "title": "", "name": null,
                        "updated": 1, "items": [],
                        // A draft to write in, which is what the sync does to
                        // the field and what the field reports as a change.
                        "draft": "half a thought"
                    }))
                    .expect("a record")),
                    None,
                    cx,
                )
                .expect("held");
                let id = chat.id;
                workspace.projects[0].sessions.push(chat);
                let session = workspace.member_of_session(id, cx).expect("a member");
                (board, session)
            });

            // The session second, so it is the pane the old focus would have
            // been dragged to.
            root.workspace.update(cx, |workspace, cx| {
                workspace.arrange(&board, &session, Side::Right, cx)
            });
            root.sync_leaves(window, cx);
            root.focus_pane(&board, window, cx);
            assert_eq!(
                Some(&root.leaf().unwrap().read(cx).entry),
                Some(&board),
                "on the board"
            );

            root.sync_composer(cx);
            board
        })
        .unwrap();

    // The composer's event is emitted, not delivered: the subscription runs
    // when the effects flush, which is after the frame that synced.
    cx.run_until_parked();

    window
        .update(cx, |root, _, cx| {
            assert_eq!(
                Some(&root.leaf().unwrap().read(cx).entry),
                Some(&board),
                "and still on the board after the sync"
            );
        })
        .unwrap();
}

/// An agent's heading carried onto a pane lands as a new session started as
/// that agent, in its workspace, made only once it lands.
#[gpui::test]
fn an_agent_lands_as_a_session_started_as_it(cx: &mut gpui::TestAppContext) {
    let scratch = Scratch::config_home("agent");
    cx.update(|cx| Theme::install(bezel::theme::Appearance::Light, cx));
    let window = cx.add_window(|window, cx| {
        Cydonia::new(Settings::default(), state::State::default(), window, cx)
    });

    window
        .update(cx, |root, _, cx| {
            let project = scratch.project("one");
            let id = root.workspace.update(cx, |workspace, cx| {
                workspace.settings.features.sessions = true;
                workspace.install_agents(
                    vec![protocol::agent::Agent {
                        name: "test".into(),
                        id: Some("test-acp".into()),
                        command: String::new(),
                        args: vec![],
                        env: Default::default(),
                    }],
                    cx,
                );
                let identity =
                    Identity::new("Alice", project.clone(), "test-acp", Default::default());
                workspace.create_identity(identity, cx).expect("kept")
            });
            let sessions = |cx: &App| root.workspace.read(cx).identity_sessions(&id, cx).len();
            assert_eq!(sessions(cx), 0, "nothing before the drop");

            let landed = Row::Agent(Machine::Local, id.clone()).landed(&root.workspace, cx);

            assert!(
                landed.now_or_never().flatten().is_some(),
                "lands as a member"
            );
            assert_eq!(sessions(cx), 1, "one session, started as the agent");
            let workspace = root.workspace.read(cx);
            assert_eq!(workspace.projects[0].path, project, "in its workspace");
        })
        .unwrap();
}

/// An archived entry leaves the sidebar's list; the library is what lists it.
#[gpui::test]
fn an_archived_entry_leaves_the_sidebar(cx: &mut gpui::TestAppContext) {
    let scratch = Scratch::config_home("archived");
    cx.update(|cx| Theme::install(bezel::theme::Appearance::Light, cx));
    let window = cx.add_window(|window, cx| {
        Cydonia::new(Settings::default(), state::State::default(), window, cx)
    });

    window
        .update(cx, |root, _, cx| {
            let (kept, put_away) = root.workspace.update(cx, |workspace, cx| {
                workspace.open_project(scratch.project("one"), cx);
                workspace.new_board(0, "Kept".into(), "ONE", cx).detach();
                workspace
                    .new_board(0, "Put away".into(), "TWO", cx)
                    .detach();
                let id = workspace.projects[0].boards[1].id.clone();
                let row = |at| Row::of_member(&workspace.board_member(0, at)?, workspace, cx);
                let rows = (row(0), row(1));
                workspace.archive_board(&id, true, cx);
                rows
            });
            let rows = root.list(cx).rows();
            assert!(rows.contains(&kept.expect("a row")), "in use stays");
            assert!(!rows.contains(&put_away.expect("a row")), "archived leaves");
        })
        .unwrap();
}

/// The library opens as a tab of the strip: an entry opened over it leaves the
/// tab where it is, bringing it back shows the library again, and closing it
/// takes the tab off.
#[gpui::test]
fn the_library_is_a_tab_of_the_strip(cx: &mut gpui::TestAppContext) {
    let scratch = Scratch::config_home("library");
    cx.update(|cx| Theme::install(bezel::theme::Appearance::Light, cx));
    let window = cx.add_window(|window, cx| {
        Cydonia::new(Settings::default(), state::State::default(), window, cx)
    });

    window
        .update(cx, |root, window, cx| {
            root.workspace.update(cx, |workspace, cx| {
                workspace.open_project(scratch.project("one"), cx);
                workspace.new_board(0, "First".into(), "ONE", cx).detach();
            });
            let library = Slot::Library {};
            let held =
                |root: &Cydonia, cx: &App| root.workspace.read(cx).strip().contains(&library);

            root.toggle_library(window, cx);
            assert!(held(root, cx) && root.library_shown(cx), "opened in front");

            root.open_board(0, 0, Opening::Kept, window, cx);
            assert!(held(root, cx), "the tab stays");
            assert!(!root.library_shown(cx), "the board is in front");

            root.show_slot(&library, window, cx);
            assert!(root.library_shown(cx), "brought back");

            root.close_library(window, cx);
            assert!(!held(root, cx), "closed");
            assert!(root.library.is_none(), "nothing held for it");
        })
        .unwrap();
}

/// The focus reaching a pane by a route that is no press on it — a page inside
/// it taking the focus from AppKit — makes that pane the focused one, so the
/// chords that act on the focused pane reach it.
#[gpui::test]
fn the_focus_landing_in_a_pane_makes_it_the_focused_one(cx: &mut gpui::TestAppContext) {
    let scratch = Scratch::config_home("focus-in");
    cx.update(|cx| Theme::install(bezel::theme::Appearance::Light, cx));
    let window = cx.add_window(|window, cx| {
        Cydonia::new(Settings::default(), state::State::default(), window, cx)
    });
    let (a, b) = window
        .update(cx, |root, window, cx| {
            let (a, b) = root.workspace.update(cx, |workspace, cx| {
                workspace.open_project(scratch.project("one"), cx);
                workspace.new_board(0, "First".into(), "ONE", cx).detach();
                workspace.new_board(0, "Second".into(), "TWO", cx).detach();
                (
                    workspace.board_member(0, 0).expect("a member"),
                    workspace.board_member(0, 1).expect("a member"),
                )
            });
            root.workspace.update(cx, |workspace, cx| {
                workspace.arrange(&a, &b, Side::Right, cx)
            });
            root.sync_leaves(window, cx);
            root.focus_pane(&a, window, cx);
            (a, b)
        })
        .unwrap();
    let mut visual = gpui::VisualTestContext::from_window(window.into(), cx);
    visual.simulate_resize(gpui::size(gpui::px(960.), gpui::px(720.)));
    // Focus is heard only in the window in front.
    visual.update(|window, _| window.activate_window());
    visual.run_until_parked();

    window
        .update(&mut visual, |root, window, cx| {
            assert_eq!(root.focused_entry(cx), Some(a.clone()));
            let other = root
                .leaves
                .iter()
                .find(|leaf| leaf.read(cx).entry == b)
                .expect("a pane on b")
                .read(cx)
                .focus
                .clone();
            window.focus(&other, cx);
        })
        .unwrap();
    // Focus changes are heard as the next frame is drawn.
    visual.update(|window, _| window.refresh());
    visual.run_until_parked();

    window
        .update(&mut visual, |root, _, cx| {
            assert_eq!(root.focused_entry(cx), Some(b.clone()));
        })
        .unwrap();
}

/// An article's first send starts as the agent working in its project, and
/// with none there it starts nothing.
#[gpui::test]
fn an_article_session_starts_as_its_projects_agent(cx: &mut gpui::TestAppContext) {
    let scratch = Scratch::config_home("article-agent");
    cx.update(|cx| Theme::install(bezel::theme::Appearance::Light, cx));
    let window = cx.add_window(|window, cx| {
        Cydonia::new(Settings::default(), state::State::default(), window, cx)
    });
    window
        .update(cx, |root, _, cx| {
            let project = scratch.project("one");
            root.workspace.update(cx, |workspace, cx| {
                workspace.settings.features.sessions = true;
                workspace.settings.features.article_threads = true;
                workspace.install_agents(
                    vec![protocol::agent::Agent {
                        name: "test".into(),
                        id: Some("test-acp".into()),
                        command: String::new(),
                        args: vec![],
                        env: Default::default(),
                    }],
                    cx,
                );
                workspace.open_project(project.clone(), cx);
                let at = workspace
                    .create_article(cx)
                    .now_or_never()
                    .flatten()
                    .expect("an article");
                let path = workspace.projects[0].articles[at].path.clone();

                assert!(workspace.article_wants_agent(&path, cx));
                assert!(
                    workspace
                        .article_session(&path, cx)
                        .now_or_never()
                        .flatten()
                        .is_none()
                );

                let identity =
                    Identity::new("Alice", project.clone(), "test-acp", Default::default());
                let id = workspace.create_identity(identity, cx).expect("kept");
                assert!(!workspace.article_wants_agent(&path, cx));
                let session = workspace
                    .article_session(&path, cx)
                    .now_or_never()
                    .flatten()
                    .expect("a session");
                let chat = workspace.session(session, cx).expect("held");
                assert_eq!(chat.identity.as_deref(), Some(id.as_str()));
                assert!(chat.article.is_some());
            });
        })
        .unwrap();
}

/// With no session in front, a new session starts as the first agent working
/// in the project in front.
#[gpui::test]
fn a_new_session_starts_as_the_front_projects_agent(cx: &mut gpui::TestAppContext) {
    let scratch = Scratch::config_home("front-agent");
    cx.update(|cx| Theme::install(bezel::theme::Appearance::Light, cx));
    let window = cx.add_window(|window, cx| {
        Cydonia::new(Settings::default(), state::State::default(), window, cx)
    });
    window
        .update(cx, |root, _, cx| {
            let (one, two) = (scratch.project("one"), scratch.project("two"));
            root.workspace.update(cx, |workspace, cx| {
                workspace.settings.features.sessions = true;
                workspace.open_project(one.clone(), cx);
                workspace.open_project(two.clone(), cx);
                let alice = workspace
                    .create_identity(
                        Identity::new("Alice", one, "test-acp", Default::default()),
                        cx,
                    )
                    .expect("kept");
                let bob = workspace
                    .create_identity(
                        Identity::new("Bob", two, "test-acp", Default::default()),
                        cx,
                    )
                    .expect("kept");
                let starts = |workspace: &Workspace| {
                    workspace
                        .session_identity(cx)
                        .map(|identity| identity.id.clone())
                };

                workspace.active = Some(1);
                assert_eq!(starts(workspace), Some(bob));
                workspace.active = Some(0);
                assert_eq!(starts(workspace), Some(alice));
            });
        })
        .unwrap();
}

/// A project is agentless until an agent works in it.
#[gpui::test]
fn a_project_is_agentless_until_an_agent_works_in_it(cx: &mut gpui::TestAppContext) {
    let scratch = Scratch::config_home("agentless");
    cx.update(|cx| Theme::install(bezel::theme::Appearance::Light, cx));
    let window = cx.add_window(|window, cx| {
        Cydonia::new(Settings::default(), state::State::default(), window, cx)
    });
    window
        .update(cx, |root, _, cx| {
            let (one, two) = (scratch.project("one"), scratch.project("two"));
            root.workspace.update(cx, |workspace, cx| {
                workspace.open_project(one.clone(), cx);
                workspace.open_project(two.clone(), cx);
                assert_eq!(workspace.agentless_projects(), [one.clone(), two.clone()]);
                workspace
                    .create_identity(
                        Identity::new("Alice", one, "test-acp", Default::default()),
                        cx,
                    )
                    .expect("kept");
                assert_eq!(workspace.agentless_projects(), [two]);
            });
        })
        .unwrap();
}

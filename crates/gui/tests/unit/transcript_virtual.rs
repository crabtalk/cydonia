use super::*;
use crate::model::{project::Project, settings::Settings, state};
use bezel::gpui::{self, Render};
use protocol::agent::Agent;
struct ChatView {
    view: gpui::Entity<SessionView>,
    width: f32,
}
impl Render for ChatView {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
            .w(px(self.width))
            .h(px(500.))
            .flex()
            .flex_col()
            .child(self.view.clone())
    }
}
#[gpui::test]
fn long_session_renders_nearby_turns_and_navigates_without_losing_selection(
    cx: &mut gpui::TestAppContext,
) {
    cx.update(|cx| Theme::install(bezel::theme::Appearance::Light, cx));
    let workspace = cx.new(|cx| Workspace::new(Settings::default(), state::State::default(), cx));
    workspace.update(cx, |workspace, cx| {
        let cwd = std::path::PathBuf::from("/nonexistent/cydonia-virtual-test");
        let mut project = Project::new(workspace.intern(crate::model::project::Machine::Local, &cwd), crate::model::project::Machine::Local, protocol::project::Project::new(cwd.clone()));
        let mut record: artifact::session::record::Record = serde_json::from_value(serde_json::json!({"id":"test", "agent":"test", "title":"", "name":null, "updated":1, "items":[]})).unwrap();
        for i in 0..1000 { record.items.push(ChatItem::User(format!("Question {i}"))); record.items.push(ChatItem::Agent(format!("Answer {i}\n\nAnother paragraph with **bold** text."))); }
        let chat = crate::model::project::HeldSession::restore(cwd, Agent {name:"test".into(), id:None, command:String::new(), args:vec![], env:Default::default()}, Ok(record), None, cx).expect("held");
        project.sessions.push(chat); workspace.projects.push(project);
    });
    let window = cx.add_window(|_, cx| ChatView {
        view: cx.new(|cx| {
            SessionView::new(
                crate::model::session::SessionId::local(1),
                None,
                Drawn::Pane,
                0.,
                workspace.clone(),
                gpui::WeakEntity::new_invalid(),
                cx,
            )
        }),
        width: 600.,
    });
    let view = window.read_with(cx, |chat, _| chat.view.clone()).unwrap();
    let mut visual = gpui::VisualTestContext::from_window(window.into(), cx);
    visual.run_until_parked();
    for width in [1000., 600.] {
        window
            .update(&mut visual, |view, _, cx| {
                view.width = width;
                cx.notify();
            })
            .unwrap();
        visual.simulate_resize(gpui::size(px(width), px(500.)));
        visual.run_until_parked();
        view.read_with(&visual, |view, _| {
            let viewport = view.state.list.state.viewport_bounds();
            assert_eq!(viewport.left(), px(0.));
            assert_eq!(viewport.right(), px(width));
            let (position, _) = view
                .state
                .selection
                .layouts(1999)
                .position(
                    markdown::Cursor::new(0, markdown::Part::Body, 0),
                    markdown::Affinity::Downstream,
                )
                .unwrap();
            assert_eq!(
                position.x,
                px(((width - CONTENT_MAX_WIDTH) / 2.).max(0.) + 24.)
            );
        });
    }
    view.read_with(&visual, |view, _| {
        assert!(view.state.selection.laid_out() < 100);
        assert!(view.state.list.state.is_following_tail());
        view.state.reveal_turn(300);
    });
    visual.update(|window, _| window.refresh());
    visual.run_until_parked();
    view.read_with(&visual, |view, _| {
        assert!(view.state.selection.is_laid_out(600));
        assert!(view.state.selection.laid_out() < 100);
        // A question and its answer are a row each.
        assert_eq!(view.state.list.state.logical_scroll_top().item_ix, 600);
    });
    workspace.update(&mut visual, |workspace, cx| {
        let chat = workspace
            .session_entity(crate::model::session::SessionId::local(1))
            .cloned()
            .expect("held");
        chat.update(cx, |chat, cx| chat.apply(&[notice("More output")], cx));
    });
    visual.run_until_parked();
    view.read_with(&visual, |view, _| {
        assert_eq!(view.state.list.state.logical_scroll_top().item_ix, 600)
    });
    let focus = view.update(&mut visual, |view, _| {
        {
            let doc = std::rc::Rc::new(markdown::parse("a selectable reply"));
            view.state.point(
                600,
                selectable::Pointer::Down(
                    markdown::Cursor::new(0, markdown::Part::Body, 0),
                    bezel::ui::input::Granularity::Char,
                ),
                &doc,
            );
            view.state.point(
                600,
                selectable::Pointer::Move(markdown::Cursor::new(0, markdown::Part::Body, 8)),
                &doc,
            );
            view.state.point(600, selectable::Pointer::Up, &doc);
        }
        view.state.selection.focus_of(600).unwrap()
    });
    visual.update(|window, cx| window.focus(&focus, cx));
    visual.run_until_parked();
    view.read_with(&visual, |view, _| view.state.reveal_turn(800));
    visual.update(|window, _| window.refresh());
    visual.run_until_parked();
    visual.simulate_keystrokes("cmd-c");
    visual.update(|_, cx| {
        assert_eq!(
            cx.read_from_clipboard()
                .and_then(|item| item.text())
                .as_deref(),
            Some("Question")
        )
    });
}

/// A turn in flight with hundreds of tool calls lists each call as a row of
/// its own, so a frame draws the calls on screen and not the whole run.
#[gpui::test]
fn a_running_turn_lists_its_work_a_step_at_a_time(cx: &mut gpui::TestAppContext) {
    cx.update(|cx| Theme::install(bezel::theme::Appearance::Light, cx));
    let workspace = cx.new(|cx| Workspace::new(Settings::default(), state::State::default(), cx));
    workspace.update(cx, |workspace, cx| {
        let cwd = std::path::PathBuf::from("/nonexistent/cydonia-running-test");
        let mut project = Project::new(workspace.intern(crate::model::project::Machine::Local, &cwd), crate::model::project::Machine::Local, protocol::project::Project::new(cwd.clone()));
        let record = serde_json::from_value(serde_json::json!({"id":"test", "agent":"test", "title":"", "name":null, "updated":1, "items":[]})).unwrap();
        let chat = crate::model::project::HeldSession::restore(cwd, Agent {name:"test".into(), id:None, command:String::new(), args:vec![], env:Default::default()}, Ok(record), None, cx).expect("held");
        // A turn in flight, as the runtime reports one.
        let mut events = vec![protocol::session::Event::Prompted {
            content: "Do a lot".into(),
            at: 1,
            flight: protocol::session::Flight {
                at: std::time::SystemTime::now(),
                used: 0,
            },
        }];
        events.extend((0..600).map(|ix| {
            protocol::session::Event::Update(Box::new(
                serde_json::from_value(serde_json::json!({
                    "sessionUpdate": "tool_call",
                    "toolCallId": ix.to_string(),
                    "title": format!("Read file {ix}"),
                    "kind": "read",
                    "status": "completed",
                }))
                .expect("a tool call"),
            ))
        }));
        chat.chat.update(cx, |chat, cx| chat.apply(&events, cx));
        project.sessions.push(chat);
        workspace.projects.push(project);
    });
    let window = cx.add_window(|_, cx| ChatView {
        view: cx.new(|cx| {
            SessionView::new(
                crate::model::session::SessionId::local(1),
                None,
                Drawn::Pane,
                0.,
                workspace.clone(),
                gpui::WeakEntity::new_invalid(),
                cx,
            )
        }),
        width: 1000.,
    });
    let view = window.read_with(cx, |chat, _| chat.view.clone()).unwrap();
    let mut visual = gpui::VisualTestContext::from_window(window.into(), cx);
    visual.run_until_parked();
    let listed = |view: &SessionView| {
        let rows = view.state.rows.borrow();
        let steps = rows
            .rows
            .iter()
            .filter(|row| matches!(row, Row::Step(_)))
            .count();
        (steps, view.state.list.visible_range().len())
    };
    view.read_with(&visual, |view, _| {
        let (steps, visible) = listed(view);
        assert_eq!(steps, 600, "the live run is open, a row per call");
        assert!(visible < 50, "{visible} rows on screen");
    });
    workspace.update(&mut visual, |workspace, cx| {
        let chat = workspace
            .session_entity(crate::model::session::SessionId::local(1))
            .cloned()
            .expect("held");
        chat.update(cx, |chat, cx| chat.apply(&[notice("Done")], cx));
    });
    visual.run_until_parked();
    view.read_with(&visual, |view, _| {
        let (_, visible) = listed(view);
        assert!(visible < 50, "{visible} rows on screen after an update");
    });
}

/// Something said in the transcript after it was drawn.
fn notice(text: &str) -> protocol::session::Event {
    protocol::session::Event::Notice {
        failed: false,
        text: text.into(),
    }
}

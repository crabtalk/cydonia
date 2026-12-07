use super::*;
use crate::model::{project::Project, settings::Settings, state};
use bezel::gpui::{self, Entity, Render};
use protocol::{agent::Agent, sessions::Handler as _};

/// The queue of one session, drawn the way a pane on it draws it.
struct QueueView(Entity<Cydonia>, crate::model::session::SessionId);

impl Render for QueueView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let on = self.1;
        let queue = self
            .0
            .update(cx, |root, cx| root.queue(on, None, window, cx));
        div().w(px(600.)).children(queue)
    }
}

#[gpui::test]
fn pending_image_only_message_has_a_gallery_and_retains_preview(cx: &mut gpui::TestAppContext) {
    cx.update(|cx| Theme::install(bezel::theme::Appearance::Light, cx));
    let window = cx.add_window(|window, cx| {
        let root =
            cx.new(|cx| Cydonia::new(Settings::default(), state::State::default(), window, cx));
        root.update(cx, |root, cx| {
            root.workspace.update(cx, |workspace, cx| {
                workspace.settings.features.sessions = true;
                let cwd = std::path::PathBuf::from("/nonexistent/cydonia-queue-test");
                let mut project = Project::new(
                    workspace.intern(crate::model::project::Machine::Local, &cwd),
                    crate::model::project::Machine::Local,
                    protocol::project::Project::new(cwd.clone()),
                );
                let record = serde_json::from_value(serde_json::json!({
                    "id":"test", "agent":"test", "title":"", "name":null, "updated":1, "items":[]
                }))
                .unwrap();
                let chat = crate::model::project::HeldSession::restore(
                    cwd,
                    Agent {
                        name: "test".into(),
                        id: None,
                        command: String::new(),
                        args: vec![],
                        env: Default::default(),
                    },
                    Ok(record),
                    None,
                    cx,
                )
                .expect("held");
                let held = chat.id.id;
                crate::model::host::Host::local(cx, |runtime| {
                    runtime.send(held, "![](</tmp/queued.png>)".into())
                });
                project.sessions.push(chat);
                project.active = Some(1);
                workspace.projects.push(project);
                workspace.active = Some(0);
            });
            root.select_session(
                crate::model::session::SessionId::local(1),
                crate::model::workspace::Opening::Preview,
                window,
                cx,
            );
        });
        QueueView(root, crate::model::session::SessionId::local(1))
    });
    let mut visual = gpui::VisualTestContext::from_window(window.into(), cx);
    visual.run_until_parked();
    let image = visual
        .debug_bounds("sent-image")
        .expect("pending image gallery");
    assert!(image.size.width > px(300.));
    assert!(image.size.height > px(0.));
    visual.simulate_click(image.center(), gpui::Modifiers::default());
    visual.run_until_parked();
    assert!(visual.debug_bounds("image-preview").is_some());
    visual.update(|window, _| window.refresh());
    visual.run_until_parked();
    assert!(visual.debug_bounds("image-preview").is_some());
}

/// A pane draws the queue of the session it is on and no other.
///
/// Two sessions in one window, one with a message waiting: the pane on the
/// other must draw nothing. Drawn off the window's active session instead,
/// every pane of a space shows the same bubble — which reads as one message
/// queued to every agent.
#[gpui::test]
fn a_queue_is_drawn_only_under_the_session_it_is_waiting_in(cx: &mut gpui::TestAppContext) {
    cx.update(|cx| Theme::install(bezel::theme::Appearance::Light, cx));
    let window = cx.add_window(|window, cx| {
        let root =
            cx.new(|cx| Cydonia::new(Settings::default(), state::State::default(), window, cx));
        root.update(cx, |root, cx| {
            root.workspace.update(cx, |workspace, cx| {
                workspace.settings.features.sessions = true;
                let cwd = std::path::PathBuf::from("/nonexistent/cydonia-queue-test");
                let mut project = Project::new(
                    workspace.intern(crate::model::project::Machine::Local, &cwd),
                    crate::model::project::Machine::Local,
                    protocol::project::Project::new(cwd.clone()),
                );
                for id in [1, 2] {
                    let record = serde_json::from_value(serde_json::json!({
                        "id":"test", "agent":"test", "title":"", "name":null,
                        "updated":1, "items":[]
                    }))
                    .unwrap();
                    let chat = crate::model::project::HeldSession::restore(
                        cwd.clone(),
                        Agent {
                            name: "test".into(),
                            id: None,
                            command: String::new(),
                            args: vec![],
                            env: Default::default(),
                        },
                        Ok(record),
                        None,
                        cx,
                    )
                    .expect("held");
                    // Only the first is waiting on anything.
                    if id == 1 {
                        let held = chat.id.id;
                        crate::model::host::Host::local(cx, |runtime| {
                            runtime.send(held, "hold this".into())
                        });
                    }
                    project.sessions.push(chat);
                }
                // And the window is on the one that is.
                project.active = Some(1);
                workspace.projects.push(project);
                workspace.active = Some(0);
            });
            root.select_session(
                crate::model::session::SessionId::local(1),
                crate::model::workspace::Opening::Preview,
                window,
                cx,
            );
        });
        QueueView(root, crate::model::session::SessionId::local(1))
    });
    window
        .update(cx, |view, window, cx| {
            let root = view.0.clone();
            root.update(cx, |root, cx| {
                assert!(
                    root.queue(crate::model::session::SessionId::local(1), None, window, cx)
                        .is_some(),
                    "the session holding it draws it"
                );
                assert!(
                    root.queue(crate::model::session::SessionId::local(2), None, window, cx)
                        .is_none(),
                    "and the session beside it draws nothing"
                );
            });
        })
        .unwrap();
}

#[gpui::test]
fn pending_cross_session_markdown_stays_within_its_bubble(cx: &mut gpui::TestAppContext) {
    cx.update(|cx| Theme::install(bezel::theme::Appearance::Light, cx));
    let window = cx.add_window(|window, cx| {
        let root =
            cx.new(|cx| Cydonia::new(Settings::default(), state::State::default(), window, cx));
        root.update(cx, |root, cx| {
            root.workspace.update(cx, |workspace, cx| {
                workspace.settings.features.sessions = true;
                let cwd = std::path::PathBuf::from("/nonexistent/cydonia-queue-test");
                let mut project = Project::new(workspace.intern(crate::model::project::Machine::Local, &cwd), crate::model::project::Machine::Local, protocol::project::Project::new(cwd.clone()));
                let record = serde_json::from_value(serde_json::json!({
                    "id":"test", "agent":"test", "title":"", "name":null, "updated":1, "items":[]
                }))
                .unwrap();
                let chat = crate::model::project::HeldSession::restore(cwd, Agent {
                        name: "test".into(),
                        id: None,
                        command: String::new(),
                        args: vec![],
                        env: Default::default(),
                    }, Ok(record), None, cx).expect("held");
                let held = chat.id.id;
 crate::model::host::Host::local(cx, |runtime| runtime.send(held, format!(
                    "from [cydonia://test#2:1](cydonia://test#2:1 \"chip\")\n\n{}\n\n- {}\n- Remove the `../../blueprint/src/lib/StepNode.svelte` import.",
                    "Please fix the remaining workflow references before continuing. ".repeat(4),
                    "Rewrite the docs for checkpoints and real graph nodes. ".repeat(3),
                )));
                project
                    .sessions
                    .push(chat);
                project.active = Some(1);
                workspace.projects.push(project);
                workspace.active = Some(0);
            });
            root.select_session(crate::model::session::SessionId::local(1), crate::model::workspace::Opening::Preview, window, cx);
        });
        QueueView(root, crate::model::session::SessionId::local(1))
    });
    let mut visual = gpui::VisualTestContext::from_window(window.into(), cx);
    visual.run_until_parked();
    let bubble = visual
        .debug_bounds("queued-message-0")
        .expect("queued bubble");
    assert!(bubble.size.width <= px(440.), "{bubble:?}");
    assert!(bubble.size.width > px(300.), "{bubble:?}");
    assert!(bubble.origin.x >= px(0.), "{bubble:?}");
    assert!(bubble.size.height < px(600.), "{bubble:?}");
}

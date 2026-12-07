//! The list's thumb under the "while scrolling" setting, on a real transcript.
use protocol::agent::Agent;

use super::*;
use crate::model::{project::Project, settings::Settings, state};
use bezel::{
    gpui::{self, Render},
    ui::AppExt as _,
};

struct ChatView {
    view: gpui::Entity<SessionView>,
}

impl Render for ChatView {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
            .w(px(800.))
            .h(px(500.))
            .flex()
            .flex_col()
            .child(self.view.clone())
    }
}

fn thumb_painted(cx: &mut gpui::VisualTestContext) -> bool {
    cx.update(|window, _| {
        let scale = window.scale_factor();
        window
            .painted_quads()
            .into_iter()
            .any(|quad| quad.bounds.size.width.0 / scale == 4.)
    })
}

#[gpui::test]
fn a_settled_transcript_hides_its_thumb(cx: &mut gpui::TestAppContext) {
    cx.update(|cx| {
        Theme::install(bezel::theme::Appearance::Light, cx);
        cx.set_scrollbar_visibility(bezel::ui::scroll::Visibility::Scrolling);
    });
    let workspace = cx.new(|cx| Workspace::new(Settings::default(), state::State::default(), cx));
    workspace.update(cx, |workspace, cx| {
        let cwd = std::path::PathBuf::from("/nonexistent/cydonia-scrollbar-test");
        let mut project = Project::new(workspace.intern(crate::model::project::Machine::Local, &cwd), crate::model::project::Machine::Local, protocol::project::Project::new(cwd.clone()));
        let mut record: artifact::session::record::Record = serde_json::from_value(serde_json::json!({"id":"test", "agent":"test", "title":"", "name":null, "updated":1, "items":[]})).unwrap();
        for i in 0..200 {
            record.items.push(ChatItem::User(format!("Question {i}")));
            record.items.push(ChatItem::Agent(format!(
                "Answer {i}\n\nAnother paragraph with **bold** text."
            )));
        }
        let chat = crate::model::project::HeldSession::restore(cwd, Agent {
                name: "test".into(),
                id: None,
                command: String::new(),
                args: vec![],
                env: Default::default(),
            }, Ok(record), None, cx).expect("held");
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
    });
    let mut visual = gpui::VisualTestContext::from_window(window.into(), cx);
    visual.run_until_parked();
    // The bar's geometry is the previous frame's, so the thumb arrives on the
    // frame after the list is first laid out.
    visual.update(|window, _| window.refresh());
    visual.run_until_parked();
    assert!(
        thumb_painted(&mut visual),
        "the thumb does not show for the scroll that reveals the transcript"
    );
    for _ in 0..3 {
        visual
            .executor()
            .advance_clock(bezel::ui::scroll::TRANSIENT_IDLE);
        visual.update(|window, _| window.refresh());
        visual.run_until_parked();
    }
    assert!(
        !thumb_painted(&mut visual),
        "an idle transcript keeps painting its thumb"
    );
}

//! An app of an MCP server's in a tab of its own: its page, or how opening it
//! stands.

use crate::{
    model::{
        project::Machine,
        served::{Run, Stage},
    },
    view::{
        kit::web::app::{AppFrame, Fit, Source},
        window::menubar,
    },
};
use artifact::session::chat::AppCall;
use bezel::{
    gpui::{Context, Entity, IntoElement, Render, Window, div, prelude::*},
    theme::{ControlSize, Sizing as _, Theme},
    ui::{
        icons::{self, Icon},
        widgets::{ButtonStyle, Buttons as _, Content as _},
    },
};
use protocol::app::Unopened;
use std::rc::Rc;

pub(crate) struct AppPage {
    /// The app's id.
    pub(crate) app: String,
    title: String,
    run: Entity<Run>,
    /// The page, and the call it was made for.
    frame: Option<(Rc<AppCall>, Entity<AppFrame>)>,
}

impl AppPage {
    pub(crate) fn new(
        app: String,
        title: String,
        run: Entity<Run>,
        cx: &mut Context<Self>,
    ) -> Self {
        cx.observe(&run, |this, run, cx| {
            run.update(cx, |run, cx| run.renew(cx));
            this.follow(cx);
        })
        .detach();
        run.update(cx, |run, cx| run.recall(cx));
        let mut page = Self {
            app,
            title,
            run,
            frame: None,
        };
        page.follow(cx);
        page
    }

    /// Show the page of the call the app was last opened with.
    fn follow(&mut self, cx: &mut Context<Self>) {
        let call = match &self.run.read(cx).stage {
            Stage::Open(call) => Some(call.clone()),
            _ => None,
        };
        let shown = self.frame.as_ref().map(|(call, _)| call);
        let same = match (&call, shown) {
            (Some(call), Some(shown)) => Rc::ptr_eq(call, shown),
            (None, None) => true,
            _ => false,
        };
        if !same {
            self.frame = call.map(|call| {
                let source = Source {
                    machine: Machine::Local,
                    project: None,
                    call: call.as_ref().clone(),
                };
                (call, cx.new(|cx| AppFrame::new(source, Fit::Pane, cx)))
            });
        }
        cx.notify();
    }
}

impl Render for AppPage {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = Theme::of(cx).clone();
        let body = div().size_full().flex().flex_col().bg(theme.bg);
        if let Some((_, frame)) = &self.frame {
            return body.child(frame.clone());
        }
        let run = self.run.read(cx);
        let server = run.app.server.clone();
        let sign_in = matches!(run.stage, Stage::Failed(Unopened::SignIn));
        let (mark, title, hint, open): (Icon, String, String, _) = match &run.stage {
            Stage::Failed(Unopened::SignIn) => (
                icons::glyph::Lock.into(),
                format!("{server} needs you to sign in"),
                "Your browser opens its sign-in page.".to_owned(),
                Some("Sign In"),
            ),
            Stage::Failed(Unopened::Unreached(why)) => (
                icons::development::ServerOff.into(),
                format!("{server} is not connected"),
                why.clone(),
                Some("Try Again"),
            ),
            Stage::Failed(Unopened::Failed(why)) => (
                icons::development::AppWindow.into(),
                "The app did not open".to_owned(),
                why.clone(),
                Some("Try Again"),
            ),
            Stage::Closed => (
                icons::development::AppWindow.into(),
                "Not open".to_owned(),
                self.title.clone(),
                Some("Open"),
            ),
            Stage::Opening | Stage::Open(_) => (
                icons::development::AppWindow.into(),
                "Opening…".to_owned(),
                self.title.clone(),
                None,
            ),
        };
        body.items_center()
            .justify_center()
            .child(theme.empty_state(mark, title, hint))
            .children(open.map(|label| {
                theme
                    .button(label, ButtonStyle::Prominent, None)
                    .control_size(ControlSize::Small)
                    .id("open-app")
                    .on_click(cx.listener(move |this, _, _, cx| {
                        if !sign_in {
                            return this.run.update(cx, |run, cx| run.reopen(cx));
                        }
                        let server = server.clone();
                        cx.defer(move |cx| {
                            menubar::workspace(cx, |root, window, cx| {
                                root.ask_mcp_sign_in(server, window, cx)
                            })
                        });
                    }))
            }))
    }
}

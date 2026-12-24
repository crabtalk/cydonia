//! An app of an MCP server's, or one loaded from a folder, in a tab of its own: its page, or how opening it
//! stands.

use crate::{
    model::{
        apps::served::{Run, Stage},
        project::Machine,
    },
    view::kit::web::app::{AppFrame, Fit, Source},
};
use artifact::session::chat::AppCall;
use bezel::{
    gpui::{Context, Entity, IntoElement, Render, Window, div, prelude::*},
    theme::{ControlSize, Sizing as _, TextStyle, Theme, Typeset as _},
    ui::{
        icons,
        scroll::{self, Axes},
        widgets::{ButtonStyle, Buttons as _, Content as _},
    },
};
use protocol::app::Build;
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
        cx.observe(&run, |this, _, cx| this.follow(cx)).detach();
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

    /// The button that opens the app again.
    fn again(
        &self,
        label: &'static str,
        theme: &Theme,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        theme
            .button(label, ButtonStyle::Prominent, None)
            .control_size(ControlSize::Small)
            .id("open-app")
            .on_click(cx.listener(|this, _, _, cx| {
                this.run.update(cx, |run, cx| run.reopen(cx));
            }))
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
        if let Some(Build::Failed(why)) = run.build()
            && matches!(run.stage, Stage::Failed(_))
        {
            return body.child(
                scroll::pane("app-build", Axes::Vertical)
                    .flex_1()
                    .min_h_0()
                    .p_4()
                    .flex()
                    .flex_col()
                    .items_start()
                    .gap_3()
                    .child(
                        div()
                            .text_style(TextStyle::Headline)
                            .text_color(theme.text)
                            .child("The app did not build"),
                    )
                    .child(
                        div()
                            .text_style(TextStyle::Callout)
                            .text_color(theme.text_muted)
                            .font_family(theme.font_mono.clone())
                            .child(why.clone()),
                    )
                    .child(self.again("Build again", &theme, cx)),
            );
        }
        let (title, hint, open) = match &run.stage {
            Stage::Failed(why) => ("The app did not open", why.clone(), Some("Try again")),
            Stage::Closed => ("Not open", self.title.clone(), Some("Open")),
            Stage::Opening if matches!(run.build(), Some(Build::Building)) => {
                ("Building…", self.title.clone(), None)
            }
            Stage::Opening | Stage::Open(_) => ("Opening…", self.title.clone(), None),
        };
        body.items_center()
            .justify_center()
            .child(theme.empty_state(icons::development::AppWindow, title, hint))
            .children(open.map(|label| self.again(label, &theme, cx)))
    }
}

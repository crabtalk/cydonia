//! An app's page in a tab of its own, with the message it has waiting, or how
//! opening it stands.

use crate::{
    model::{
        project::Machine,
        served::{Run, Stage},
        workspace::Workspace,
    },
    view::{
        kit::{
            menu::{self, Act, MenuHost},
            new,
            web::app::{AppFrame, Fit, FrameEvent, Source, To},
        },
        window::menubar,
    },
};
use artifact::session::chat::AppCall;
use bezel::{
    gpui::{
        App, Context, Entity, IntoElement, Render, SharedString, Subscription, Window, div,
        prelude::*, px,
    },
    theme::{ControlSize, Sizing as _, Theme},
    ui::{
        context_menu::{ContextMenu, Place},
        icons::{self, Icon},
        menu::Item,
        widgets::{ButtonStyle, Buttons as _, Content as _},
    },
};
use protocol::{app::Unopened, window::Viewed};
use std::rc::Rc;

pub(crate) struct AppPage {
    /// The app's id.
    pub(crate) app: String,
    title: String,
    run: Entity<Run>,
    /// The page, and the call it was made for.
    frame: Option<(Rc<AppCall>, Entity<AppFrame>, [Subscription; 2])>,
    workspace: Entity<Workspace>,
    /// The agent identity picked to send the page's messages to, by id.
    to: Option<SharedString>,
    menu: ContextMenu<Self, ()>,
}

impl MenuHost for AppPage {
    type Key = ();

    fn menu(&self) -> &ContextMenu<Self, ()> {
        &self.menu
    }

    fn menu_mut(&mut self) -> &mut ContextMenu<Self, ()> {
        &mut self.menu
    }
}

impl AppPage {
    pub(crate) fn new(
        app: String,
        title: String,
        run: Entity<Run>,
        workspace: Entity<Workspace>,
        cx: &mut Context<Self>,
    ) -> Self {
        // The agents a message may go to.
        cx.observe(&workspace, |_, _, cx| cx.notify()).detach();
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
            workspace,
            to: None,
            menu: ContextMenu::default(),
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
        let shown = self.frame.as_ref().map(|(call, ..)| call);
        let same = match (&call, shown) {
            (Some(call), Some(shown)) => Rc::ptr_eq(call, shown),
            (None, None) => true,
            _ => false,
        };
        if !same {
            self.frame = call.map(|call| {
                let source = Source {
                    machine: Machine::Local,
                    session: None,
                    project: None,
                    call: call.as_ref().clone(),
                };
                let id = self.frame.as_ref().map(|(_, frame, _)| frame.read(cx).id);
                let frame = cx.new(|cx| {
                    let mut frame = AppFrame::new(source, Fit::Pane, cx);
                    // The page opened again is the same one to an agent.
                    frame.id = id.unwrap_or(frame.id);
                    frame
                });
                let heard = [
                    cx.observe(&frame, |_, _, cx| cx.notify()),
                    cx.subscribe(&frame, |this, _, event: &FrameEvent, cx| {
                        if let FrameEvent::Said(text) = event
                            && let Some((agent, ..)) = this.agents(cx).into_iter().next()
                        {
                            this.workspace.update(cx, |workspace, cx| {
                                workspace.message(&agent, text.clone(), cx)
                            });
                        }
                    }),
                ];
                (call, frame, heard)
            });
        }
        cx.notify();
    }

    /// The page, and what it last said it shows.
    pub(crate) fn viewed(&self, cx: &App) -> Option<Viewed> {
        self.frame.as_ref()?.1.read(cx).viewed()
    }

    /// The page, where it is running.
    #[cfg(not(target_os = "linux"))]
    pub(crate) fn live(&self, cx: &App) -> Option<Entity<AppFrame>> {
        let (_, frame, _) = self.frame.as_ref()?;
        frame.read(cx).is_live().then(|| frame.clone())
    }

    /// The agents a message of the page's may go to: first the one picked, or
    /// the one a new session would start as.
    fn agents(&self, cx: &App) -> Vec<(SharedString, String, Icon)> {
        let workspace = self.workspace.read(cx);
        let offered = new::offered(workspace, Machine::Local, None);
        if !offered.sessions {
            return Vec::new();
        }
        let mut agents = offered.agents;
        let usual = workspace.session_identity(cx).map(|held| held.id.as_str());
        let picked = self.to.as_deref();
        let first = [picked, usual]
            .into_iter()
            .flatten()
            .find_map(|id| agents.iter().position(|(at, ..)| at.as_ref() == id));
        if let Some(first) = first {
            agents[..=first].rotate_right(1);
        }
        agents
    }

    /// Who the message waiting goes to: the agent's name, which opens the list
    /// of them.
    fn to(&self, window: &mut Window, cx: &mut Context<Self>) -> To {
        let agents = self.agents(cx);
        let Some((_, name, _)) = agents.first().cloned() else {
            return To::Nobody;
        };
        let theme = Theme::of(cx).clone();
        let button = theme
            .button(name, ButtonStyle::Secondary, None)
            .control_size(ControlSize::Small)
            .gap(px(4.))
            .child(
                icons::icon(icons::arrows::ChevronDown)
                    .size(px(11.))
                    .flex_none()
                    .text_color(theme.text_muted),
            )
            .id("app-message-to")
            .relative()
            .on_click(cx.listener(|this, _, window, cx| {
                this.toggle_menu((), Place::AboveEnd, |this, _, cx| this.rows(cx), window, cx);
            }));
        let list = self.menu_here(&(), "app-message-agents", window, cx);
        To::Agent(
            self.menu_trigger(button, (), cx)
                .children(list)
                .into_any_element(),
        )
    }

    fn rows(&self, cx: &App) -> Vec<(Item, Act<Self>)> {
        let mut agents = self.agents(cx);
        let first = agents.first().map(|(id, ..)| id.clone());
        agents.sort_by_cached_key(|(_, name, _)| name.to_lowercase());
        agents
            .into_iter()
            .map(|(id, name, icon)| {
                let item = Item::action(name)
                    .with_icon(icon)
                    .checked(first.as_ref() == Some(&id));
                menu::row(item, move |this: &mut Self, _, _| {
                    this.to = Some(id.clone())
                })
            })
            .collect()
    }
}

impl Render for AppPage {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = Theme::of(cx).clone();
        let body = div().size_full().flex().flex_col().bg(theme.bg);
        if let Some((_, frame, _)) = &self.frame {
            let frame = frame.clone();
            let question = frame.read(cx).asks().then(|| {
                let to = self.to(window, cx);
                frame.update(cx, |frame, cx| frame.question(to, cx))
            });
            return body
                .child(div().flex_1().min_h_0().child(frame))
                .children(question.flatten());
        }
        let run = self.run.read(cx);
        let server = run.server.clone();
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

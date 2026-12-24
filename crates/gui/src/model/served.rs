//! The apps this machine's MCP servers offer to open, and what opening each
//! came to. An app of another machine's servers is not among them.

use crate::model::{host::Host, project::Machine};
use artifact::session::chat::AppCall;
use bezel::gpui::{App, AppContext as _, Context, Entity, Task};
use protocol::{
    app::{self, Event, Unopened},
    apps::Request,
};
use std::rc::Rc;

/// Whether this build has a web view to show an app's page in.
pub const SHOWN: bool = cfg!(not(target_os = "linux"));

/// What an app's id starts with.
const ID: &str = "mcp:";

pub struct ServedApp {
    /// Names it in the spaces and the tabs kept across a launch.
    pub id: String,
    pub app: app::App,
    pub run: Entity<Run>,
}

/// One app's page, as every tab on it shows it.
pub struct Run {
    pub app: app::App,
    pub stage: Stage,
    /// Whether what it shows was asked for since the launch.
    fresh: bool,
    /// Whether its server said its tools or pages changed since.
    outdated: bool,
    _asked: Task<()>,
}

pub enum Stage {
    /// Not opened since the launch, and nothing kept from before it.
    Closed,
    Opening,
    Open(Rc<AppCall>),
    Failed(Unopened),
}

impl ServedApp {
    pub fn new(app: app::App, cx: &mut App) -> Self {
        Self {
            id: Self::id_of(&app),
            run: cx.new(|_| Run {
                app: app.clone(),
                stage: Stage::Closed,
                fresh: false,
                outdated: false,
                _asked: Task::ready(()),
            }),
            app,
        }
    }

    pub fn id_of(app: &app::App) -> String {
        format!("{ID}{}/{}", app.server, app.tool)
    }
}

impl Run {
    /// Open the app, unless it is open. Called on the user's own action alone:
    /// it calls the server's tool.
    pub fn open(&mut self, cx: &mut Context<Self>) {
        if !self.fresh || self.outdated || matches!(self.stage, Stage::Failed(_)) {
            self.reopen(cx);
        }
    }

    /// [`Self::open`], whether or not it is open.
    pub fn reopen(&mut self, cx: &mut Context<Self>) {
        self.stage = Stage::Opening;
        self.call(cx);
    }

    /// Its server said its tools or pages changed.
    pub fn outdate(&mut self, cx: &mut Context<Self>) {
        self.outdated = true;
        cx.notify();
    }

    /// Open the app again where its server changed since the user opened it,
    /// showing what it has until that is answered. Called by a tab showing it.
    pub fn renew(&mut self, cx: &mut Context<Self>) {
        if self.fresh && self.outdated {
            self.call(cx);
        }
    }

    /// Call the app's tool, and show what it comes to.
    fn call(&mut self, cx: &mut Context<Self>) {
        self.fresh = true;
        self.outdated = false;
        let app::App { server, tool, .. } = self.app.clone();
        let answer = Host::ask(cx, Machine::Local, move |ticket| Request::open {
            server,
            tool,
            ticket,
        });
        self._asked = cx.spawn(async move |this, cx| {
            let stage = match answer.await {
                Ok(Event::Opened { call, .. }) => {
                    call.map_or_else(Stage::Failed, |call| Stage::Open(Rc::new(call)))
                }
                _ => Stage::Failed(Unopened::Failed("it was not answered".to_owned())),
            };
            this.update(cx, |this, cx| {
                this.stage = stage;
                cx.notify();
            })
            .ok();
        });
        cx.notify();
    }

    /// Show what opening it last came to, where that was kept. Calls nothing
    /// of the server's.
    pub fn recall(&mut self, cx: &mut Context<Self>) {
        if !matches!(self.stage, Stage::Closed) {
            return;
        }
        let app::App { server, tool, .. } = self.app.clone();
        let answer = Host::ask(cx, Machine::Local, move |ticket| Request::kept {
            server,
            tool,
            ticket,
        });
        self._asked = cx.spawn(async move |this, cx| {
            if let Ok(Event::Kept {
                call: Some(call), ..
            }) = answer.await
            {
                this.update(cx, |this, cx| {
                    this.stage = Stage::Open(Rc::new(call));
                    cx.notify();
                })
                .ok();
            }
        });
    }
}

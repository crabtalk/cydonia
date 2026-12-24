//! The apps this machine's MCP servers offer to open and those loaded from a
//! folder, and what opening each came to. An app of another machine's is not
//! among them.

use crate::model::{host::Host, project::Machine};
use artifact::session::chat::AppCall;
use bezel::gpui::{App, AppContext as _, Context, Entity, Task};
use protocol::{
    app::{self, Build, Event},
    apps::Request,
};
use std::rc::Rc;

/// Whether this build has a web view to show an app's page in.
pub const SHOWN: bool = cfg!(not(target_os = "linux"));

/// What an app's id starts with.
const ID: &str = "mcp:";

/// What marks an app built on this machine.
const LOCAL: &str = "Local";

pub struct ServedApp {
    /// Names it in the spaces and the tabs kept across a launch.
    pub id: String,
    pub app: app::App,
    pub run: Entity<Run>,
}

/// One app's page, as every tab on it shows it.
pub struct Run {
    app: app::App,
    pub stage: Stage,
    /// Whether what it shows was asked for since the launch.
    fresh: bool,
    /// The digest of the build a loaded app was last heard to be served from.
    served: Option<String>,
    _asked: Task<()>,
}

pub enum Stage {
    /// Not opened since the launch, and nothing kept from before it.
    Closed,
    Opening,
    Open(Rc<AppCall>),
    Failed(String),
}

impl ServedApp {
    pub fn new(app: app::App, cx: &mut App) -> Self {
        Self {
            id: Self::id_of(&app),
            run: cx.new(|_| Run {
                app: app.clone(),
                stage: Stage::Closed,
                fresh: false,
                served: None,
                _asked: Task::ready(()),
            }),
            app,
        }
    }

    pub fn id_of(app: &app::App) -> String {
        format!("{ID}{}/{}", app.server, app.tool)
    }

    /// What tells it from others of its name: the server it is of, or that it
    /// is built on this machine.
    pub fn badge(&self) -> &str {
        match self.app.local {
            Some(_) => LOCAL,
            None => &self.app.server,
        }
    }

    /// The id of the loaded app asked by `server`.
    pub fn id_of_loaded(server: &str) -> String {
        format!("{ID}{server}/")
    }
}

impl Run {
    /// Open the app, unless it is open. Called on the user's own action alone:
    /// it calls the server's tool.
    pub fn open(&mut self, cx: &mut Context<Self>) {
        if !self.fresh || matches!(self.stage, Stage::Failed(_)) {
            self.reopen(cx);
        }
    }

    /// [`Self::open`], whether or not it is open.
    pub fn reopen(&mut self, cx: &mut Context<Self>) {
        self.fresh = true;
        self.stage = Stage::Opening;
        self.ask(cx);
        cx.notify();
    }

    /// How the last build of a loaded app stands.
    pub fn build(&self) -> Option<&Build> {
        self.app.local.as_ref().map(|local| &local.build)
    }

    /// Take `app` as its server lists it now. A loaded app that is open is
    /// opened again on each new build, what it shows staying until that
    /// answers, and shows why one failed.
    pub fn listed(&mut self, app: app::App, cx: &mut Context<Self>) {
        if self.app == app {
            return;
        }
        self.app = app;
        match self.build().cloned() {
            Some(Build::Failed(why)) if self.fresh => {
                self._asked = Task::ready(());
                self.stage = Stage::Failed(why);
            }
            Some(Build::Ready(digest)) => {
                let before = self.served.replace(digest.clone());
                let anew = before.is_some_and(|before| before != digest);
                if self.fresh && (anew || matches!(self.stage, Stage::Failed(_))) {
                    self.ask(cx);
                }
            }
            _ => {}
        }
        cx.notify();
    }

    fn ask(&mut self, cx: &mut Context<Self>) {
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
                _ => Stage::Failed("it was not answered".to_owned()),
            };
            this.update(cx, |this, cx| {
                this.stage = stage;
                cx.notify();
            })
            .ok();
        });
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

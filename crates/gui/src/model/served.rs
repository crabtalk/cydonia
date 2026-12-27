//! The apps this machine's MCP servers have, and what opening each of their
//! pages came to. An app of another machine's servers is not among them.

use crate::model::{host::Host, pages::Pages, project::Machine};
use artifact::session::chat::AppCall;
use base64::{Engine as _, prelude::BASE64_STANDARD};
use bezel::gpui::{App, AppContext as _, Context, Entity, Image, ImageFormat, Task};
use protocol::{
    app::{self, Event, Unopened},
    apps::Request,
};
use std::{rc::Rc, sync::Arc};

/// Whether this build has a web view to show an app's page in.
pub const SHOWN: bool = cfg!(not(target_os = "linux"));

/// What a page's id starts with.
const ID: &str = "mcp:";

/// An MCP server that has pages.
pub struct ServedApp {
    /// The server's name in Settings › MCP.
    pub server: String,
    pub title: String,
    /// The server's own icon, where it has one that can be drawn.
    pub icon: Option<Arc<Image>>,
    /// The icon as it was announced.
    drawn: Option<String>,
    /// In the server's order. Never empty.
    pub pages: Vec<ServedPage>,
}

/// One page of an app's.
pub struct ServedPage {
    /// Names it in the spaces and the tabs kept across a launch.
    pub id: String,
    pub screen: app::Screen,
    pub run: Entity<Run>,
}

/// One page, as every tab on it shows it.
pub struct Run {
    pub server: String,
    tool: String,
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
    /// `app`, what is open of `held`, the same app as last announced, carried
    /// over.
    pub fn new(app: app::App, held: Option<Self>, cx: &mut App) -> Self {
        let app::App {
            server,
            title,
            icon: drawn,
            pages,
        } = app;
        let (mut runs, icon) = match held {
            Some(held) => (held.pages, (held.drawn == drawn).then_some(held.icon)),
            None => (Vec::new(), None),
        };
        let icon = icon.unwrap_or_else(|| {
            let png = BASE64_STANDARD.decode(drawn.as_ref()?).ok()?;
            Some(Arc::new(Image::from_bytes(ImageFormat::Png, png)))
        });
        let pages = pages
            .into_iter()
            .map(|screen| {
                let id = ServedPage::id_of(&server, &screen.tool);
                let run = match runs.iter().position(|page| page.id == id) {
                    Some(ix) => runs.swap_remove(ix).run,
                    None => cx.new(|_| Run {
                        server: server.clone(),
                        tool: screen.tool.clone(),
                        stage: Stage::Closed,
                        fresh: false,
                        outdated: false,
                        _asked: Task::ready(()),
                    }),
                };
                ServedPage { id, screen, run }
            })
            .collect();
        Self {
            server,
            title,
            icon,
            drawn,
            pages,
        }
    }
}

impl ServedPage {
    pub fn id_of(server: &str, tool: &str) -> String {
        format!("{ID}{server}/{tool}")
    }
}

impl Run {
    /// Open the page, unless it is open. Called on the user's own action alone:
    /// it calls the server's tool, but for a page that saved its place, which is
    /// returned to.
    pub fn open(&mut self, cx: &mut Context<Self>) {
        if self.outdated || matches!(self.stage, Stage::Failed(_)) {
            self.reopen(cx);
        } else if !self.fresh {
            if !matches!(self.stage, Stage::Open(_)) {
                self.stage = Stage::Opening;
            }
            self.call(false, cx);
        }
    }

    /// Call the server's tool for the page, whether or not it is open.
    pub fn reopen(&mut self, cx: &mut Context<Self>) {
        self.stage = Stage::Opening;
        self.call(true, cx);
    }

    /// Its server said its tools or pages changed.
    pub fn outdate(&mut self, cx: &mut Context<Self>) {
        self.outdated = true;
        cx.notify();
    }

    /// Open the page again where its server changed since the user opened it,
    /// showing what it has until that is answered. Called by a tab showing it.
    pub fn renew(&mut self, cx: &mut Context<Self>) {
        if self.fresh && self.outdated {
            self.call(true, cx);
        }
    }

    /// Open the page, and show what it comes to. Calls its tool for certain
    /// where `again`.
    fn call(&mut self, again: bool, cx: &mut Context<Self>) {
        self.fresh = true;
        self.outdated = false;
        let (server, tool) = (self.server.clone(), self.tool.clone());
        let answer = Host::ask(cx, Machine::Local, move |ticket| Request::open {
            server,
            tool,
            again,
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
                // The call on screen goes on as it is.
                if let (Stage::Open(shown), Stage::Open(call)) = (&this.stage, &stage)
                    && !call.id.is_empty()
                    && shown.id == call.id
                {
                    return;
                }
                Pages::forget(Machine::Local, &this.server, cx);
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
        let (server, tool) = (self.server.clone(), self.tool.clone());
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

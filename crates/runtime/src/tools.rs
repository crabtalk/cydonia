//! The runtime's side of [`mcp::rail`]: the hand the MCP tools reach it by,
//! and the settings they are served under.
//!
//! What the hand reads — the open projects, the offered agents — it answers
//! on the calling thread from what the runtime last left it. What only a
//! window can do it asks of [`Windows`] off that thread. A change to the
//! runtime waits in the runtime's inbox for [`Runtime::poll`].

use crate::{
    Runtime,
    agent::{acp, serve},
    identity::{Shelf, Store as _},
    settings::{self, File, Listed, Mcp},
    windows::{Answer, Windows},
};
use cupola::Service;
use mcp::rail::{self, Browse, Change, PageTarget, Request};
use protocol::{artboards, browser, focus, projects, sessions::Handler as _};
use std::{
    path::PathBuf,
    sync::{Arc, PoisonError, RwLock, mpsc},
};
use tokio::sync::{Notify, mpsc::UnboundedSender};

/// What the hand answers without the runtime: shared with it, and written by
/// it as what they hold changes.
#[derive(Clone, Default)]
pub(crate) struct Offered {
    open: Arc<RwLock<Vec<PathBuf>>>,
    agents: Arc<RwLock<Vec<rail::Agent>>>,
}

impl Offered {
    pub(crate) fn set_open(&self, open: Vec<PathBuf>) {
        *self.open.write().unwrap_or_else(PoisonError::into_inner) = open;
    }

    fn open(&self) -> Vec<PathBuf> {
        self.open
            .read()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }

    fn agents(&self) -> Vec<rail::Agent> {
        self.agents
            .read()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }
}

/// What the hand holds.
struct Hand {
    offered: Offered,
    windows: Windows,
    asked: UnboundedSender<Request>,
    wake: Arc<Notify>,
}

impl Hand {
    fn answer(&self, request: Request) -> Result<(), String> {
        match request {
            Request::Open(reply) => {
                let _ = reply.send(self.offered.open());
            }
            Request::Agents(reply) => {
                let _ = reply.send(self.offered.agents());
            }
            Request::BoardView(reply) => {
                let _ = reply.send(File::read().board_view());
            }
            Request::Shown(reply) => {
                let asked = self
                    .windows
                    .call::<focus::Service>(focus::Request::shown {});
                Self::reply::<focus::Service, _>(asked, reply, |response| match response {
                    focus::Response::shown(shown) => Some(Ok(shown)),
                    _ => None,
                });
            }
            Request::Start(start) => {
                let asked = self.windows.call::<focus::Service>(focus::Request::start {
                    project: start.project,
                    agent: start.agent,
                    message: start.message,
                });
                Self::reply::<focus::Service, _>(asked, start.reply, |response| match response {
                    focus::Response::start(started) => Some(started),
                    _ => None,
                });
            }
            Request::Browse(Browse {
                project,
                target,
                act,
                reply,
            }) => match target {
                PageTarget::Tab(tab) => {
                    let asked = self
                        .windows
                        .call::<browser::Service>(browser::Request::act { project, tab, act });
                    Self::reply::<browser::Service, _>(asked, reply, |response| match response {
                        browser::Response::act(page) => Some(page),
                        _ => None,
                    });
                }
                PageTarget::Artboard(artboard) => {
                    let asked = self
                        .windows
                        .call::<artboards::Service>(artboards::Request::act {
                            project,
                            artboard,
                            act,
                        });
                    Self::reply::<artboards::Service, _>(asked, reply, |response| match response {
                        artboards::Response::act(page) => Some(page),
                        _ => None,
                    });
                }
            },
            Request::Change(Change::Open(path)) => {
                if let Ok(asked) = self.windows.call::<focus::Service>(focus::Request::front {
                    project: path.clone(),
                }) {
                    acp::runtime().spawn(asked);
                }
                self.ask(Request::Change(Change::Open(path)))?;
            }
            request @ (Request::Change(_)
            | Request::Send(_)
            | Request::Wait(_)
            | Request::Tables(_)) => self.ask(request)?,
        }
        Ok(())
    }

    /// Leave `request` in the runtime's inbox for its next poll.
    fn ask(&self, request: Request) -> Result<(), String> {
        self.asked
            .send(request)
            .map_err(|_| "the cydonia runtime has stopped".to_owned())?;
        self.wake.notify_one();
        Ok(())
    }

    /// Send what `asked` is answered with to `reply`, as `answer` reads it,
    /// once it is; or why it is not.
    fn reply<S: Service, T: Send + 'static>(
        asked: Result<Answer<S>, String>,
        reply: mpsc::Sender<Result<T, String>>,
        answer: impl FnOnce(S::Response) -> Option<Result<T, String>> + Send + 'static,
    ) {
        let asked = match asked {
            Ok(asked) => asked,
            Err(refused) => {
                let _ = reply.send(Err(refused));
                return;
            }
        };
        acp::runtime().spawn(async move {
            let answered = asked.await.and_then(|response| {
                answer(response)
                    .unwrap_or_else(|| Err(format!("{} answered another call", S::NAME)))
            });
            let _ = reply.send(answered);
        });
    }
}

impl Runtime {
    /// Answer the MCP tools from this runtime, and serve them as this
    /// machine's `settings.toml` says. Replaces any hand installed before.
    pub fn serve_tools(&mut self) {
        let hand = Hand {
            offered: self.offered.clone(),
            windows: self.windows.clone(),
            asked: self.asked.clone(),
            wake: self.wake.clone(),
        };
        rail::install(move |request| hand.answer(request));
        let (boards, wake) = (self.boards.clone(), self.wake.clone());
        rail::serve_boards(move |work| {
            let mut boards = boards.lock().unwrap_or_else(PoisonError::into_inner);
            boards.land();
            boards.forget_closed();
            work(&mut *boards);
            if boards.changed() {
                wake.notify_one();
            }
        });
        let (canvases, wake) = (self.canvases.clone(), self.wake.clone());
        rail::serve_canvases(move |work| {
            let mut canvases = canvases.lock().unwrap_or_else(PoisonError::into_inner);
            canvases.land();
            canvases.forget_closed();
            work(&mut *canvases);
            if canvases.changed() {
                wake.notify_one();
            }
        });
        let (designs, wake) = (self.designs.clone(), self.wake.clone());
        rail::serve_designs(move |work| {
            let mut designs = designs.lock().unwrap_or_else(PoisonError::into_inner);
            designs.land();
            designs.forget_closed();
            work(&mut *designs);
            if designs.changed() {
                wake.notify_one();
            }
        });
        self.reload_agents();
        self.reload_mcp();
    }

    /// Read the agents the tools offer again: every identity, and the agents
    /// `settings.toml` lists.
    pub fn reload_agents(&mut self) {
        let identities = Shelf::all();
        let listed = settings::agents(Listed::read().agents);
        let agents = identities
            .iter()
            .map(rail::Agent::from)
            .chain(listed.into_iter().map(|agent| rail::Agent {
                name: agent.name,
                id: agent.id,
                workspace: None,
                mode: artifact::session::mode::Mode::Gui,
            }))
            .map(|mut agent| {
                if let Some(workspace) = &mut agent.workspace {
                    *workspace = workspace
                        .canonicalize()
                        .unwrap_or_else(|_| workspace.clone());
                }
                agent
            })
            .collect();
        *self
            .offered
            .agents
            .write()
            .unwrap_or_else(PoisonError::into_inner) = agents;
    }

    /// MCP's settings, as last read or set.
    pub fn mcp(&self) -> Mcp {
        self.mcp
    }

    /// Read MCP's settings from `settings.toml` again, and serve the tools as
    /// they say.
    pub fn reload_mcp(&mut self) {
        let file = File::read();
        self.mcp = file.mcp();
        self.gates = file.gates();
        self.apply_mcp();
    }

    /// Write `mcp` to `settings.toml`, and serve the tools as it says. A
    /// failed write changes nothing.
    pub fn set_mcp(&mut self, mcp: Mcp) -> anyhow::Result<()> {
        mcp.write(&self.mcp)?;
        self.mcp = mcp;
        self.apply_mcp();
        Ok(())
    }

    fn apply_mcp(&self) {
        let (sessions, browser) = self.gates;
        serve::serve(self.mcp.serve && sessions);
        serve::set_write(self.mcp.write);
        serve::set_browser(browser && self.mcp.browser_read, self.mcp.browser_act);
        serve::set_delete(self.mcp.delete);
    }

    /// Answer what the tools asked of the runtime since the last poll.
    pub(crate) fn answer_tools(&mut self) {
        while let Ok(request) = self.asks.try_recv() {
            match request {
                Request::Change(Change::Open(path)) => {
                    projects::Handler::open_project(self, path);
                }
                Request::Change(Change::Close(path)) => {
                    projects::Handler::close_project(self, path);
                }
                Request::Send(delivery) => {
                    let sent = match self.by_record(&delivery.session) {
                        Some(id) => self.deliver(id, delivery.message),
                        None => Err("the session is not open in Cydonia".to_owned()),
                    };
                    let _ = delivery.reply.send(sent);
                }
                Request::Change(Change::Rename { session, title }) => {
                    if let Some(id) = self.by_record(&session) {
                        self.retitle(id, title);
                    }
                }
                Request::Change(Change::Label { session, labels }) => {
                    if let Some(id) = self.by_record(&session) {
                        self.label(id, labels);
                    }
                }
                Request::Change(Change::Cancel { session }) => {
                    if let Some(id) = self.by_record(&session) {
                        self.cancel(id);
                    }
                }
                Request::Tables(call) => self.answer_table(call),
                Request::Wait(wait) => match self.by_record(&wait.session) {
                    Some(id) => self.wait(id, wait.reply),
                    None => {
                        let _ = wait
                            .reply
                            .send(Err("the session is not open in Cydonia".to_owned()));
                    }
                },
                _ => {}
            }
        }
    }

    /// Send `content` to session `id` as a person typing into it would: its
    /// transcript read back, an archived session brought back into use, and
    /// an idle one pointed at its agent again. Refused where the session is
    /// not held, or where it has no agent and `[features] sessions` is off;
    /// the latter is said in the session too.
    pub fn deliver(&mut self, id: u64, content: String) -> Result<(), String> {
        if !self.load_history(id) {
            return Err("the session is not open in Cydonia".to_owned());
        }
        let (sessions, _) = self.gates;
        if !sessions && !self.session(id).is_some_and(|state| state.live()) {
            let off = "sessions are off — turn them on in Settings › Features".to_owned();
            self.notice(id, true, off.clone());
            return Err(off);
        }
        if self.session(id).is_some_and(|state| state.closed) {
            self.unarchive(id);
        }
        if self
            .session(id)
            .is_some_and(|state| state.idle() && state.resumable())
        {
            self.resume(id);
        }
        self.send(id, content);
        Ok(())
    }
}

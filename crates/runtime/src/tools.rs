//! The runtime's side of [`mcp::rail`]: the hand the MCP tools reach it by,
//! and the settings they are served under.
//!
//! What the hand reads — the open projects, the offered agents — it answers
//! on the calling thread from what the runtime last left it. What only a
//! window can do it asks of [`Windows`] off that thread. An agent's change to
//! an article's markdown is made on the calling thread, or asked of the
//! window holding the article open. A search runs on the calling thread, and a
//! table call on the tables thread. A change to the runtime waits in the
//! runtime's inbox for [`Runtime::poll`].

use crate::{
    Runtime,
    agent::{acp, mcp::McpServer, serve},
    articles::{Articles, Written},
    gateway::Gateway,
    identity::{Shelf, Store as _},
    sessions::Held,
    settings::{self, File, Listed, Mcp},
    tables::Tables,
    team,
    windows::{Answer, Windows},
    worker::Worker,
};
use artifact::session::mode::Mode;
use cupola::Service;
use mcp::rail::{
    self, Address, Addressed, ArticleWrite, Browse, Change, Frames, PageTarget, Request, Servers,
    ServersCall, Start, Suggested, Suggestion, Write,
};
use protocol::{
    agent::Agent,
    artboards, browser, editors, focus, frames, project, projects, servers,
    session::{Connection, Opening, Started, State},
    sessions::{self, Handler as _},
};
use std::{
    path::{Path, PathBuf},
    sync::{Arc, Mutex, PoisonError, RwLock, mpsc},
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
    articles: Arc<Mutex<Articles>>,
    tables: Tables,
    writer: Worker,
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
                PageTarget::App(page) => {
                    let asked = self
                        .windows
                        .call::<browser::Service>(browser::Request::app { project, page, act });
                    Self::reply::<browser::Service, _>(asked, reply, |response| match response {
                        browser::Response::app(page) => Some(page),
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
            Request::Frames(Frames {
                project,
                film,
                trying,
                at,
                reply,
            }) => {
                let asked = self.windows.call::<frames::Service>(frames::Request::draw {
                    project,
                    film,
                    trying,
                    at,
                });
                Self::reply::<frames::Service, _>(asked, reply, |response| match response {
                    frames::Response::draw(page) => Some(page),
                    _ => None,
                });
            }
            Request::Change(Change::Open(path)) => {
                if let Ok(asked) = self.windows.call::<focus::Service>(focus::Request::front {
                    project: path.clone(),
                }) {
                    acp::runtime().spawn(asked);
                }
                self.ask(Request::Change(Change::Open(path)))?;
            }
            Request::Article(write) => self.write_article(write),
            Request::Tables(call) => self.tables.answer(call),
            request @ (Request::Change(_)
            | Request::Start(_)
            | Request::Send(_)
            | Request::Wait(_)
            | Request::Address(_)
            | Request::Servers(_)
            | Request::Suggest(_)) => self.ask(request)?,
        }
        Ok(())
    }

    /// Make an agent's change to an article's markdown, or ask the window
    /// holding the article open to: in its document, where it can be undone.
    /// With no window serving [`editors`], the article is let go and the
    /// change made here.
    fn write_article(&self, write: ArticleWrite) {
        let ArticleWrite {
            project,
            article,
            write,
            reply,
        } = write;
        let made = self.on_articles(|articles| match &write {
            Write::Replace { old, new, all } => {
                articles.replace(&project, &article, old, new, *all)
            }
            Write::Rewrite(markdown) => articles
                .rewrite(&project, &article, markdown.clone())
                .map(|made| (1, made)),
        });
        let (count, change) = match made {
            Err(refused) => {
                let _ = reply.send(Err(refused));
                return;
            }
            Ok((count, Written::Made)) => {
                let _ = reply.send(Ok(count));
                return;
            }
            Ok((count, Written::Held(change))) => (count, change),
        };
        let asked = self
            .windows
            .call::<editors::Service>(editors::Request::edit {
                project: project.clone(),
                article: article.clone(),
                change,
            });
        if asked.is_err() {
            let made = self.on_articles(|articles| {
                articles.release(&project, &article);
                match write {
                    Write::Replace { old, new, all } => {
                        articles.replace(&project, &article, &old, &new, all)
                    }
                    Write::Rewrite(markdown) => articles
                        .rewrite(&project, &article, markdown)
                        .map(|made| (1, made)),
                }
            });
            let _ = reply.send(made.map(|(count, _)| count));
            return;
        }
        Self::reply::<editors::Service, _>(asked, reply, move |response| match response {
            editors::Response::edit(made) => Some(made.map(|()| count)),
            _ => None,
        });
    }

    /// `work` on the runtime's articles, the runtime woken where it changed
    /// them.
    fn on_articles<T>(&self, work: impl FnOnce(&mut Articles) -> T) -> T {
        self.writer.settle();
        let mut articles = self.articles.lock().unwrap_or_else(PoisonError::into_inner);
        articles.land();
        let out = work(&mut articles);
        if articles.changed() {
            self.wake.notify_one();
        }
        out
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
            articles: self.articles.clone(),
            tables: self.tables.clone(),
            writer: self.writer.clone(),
            asked: self.asked.clone(),
            wake: self.wake.clone(),
        };
        rail::install(move |request| hand.answer(request));
        let (articles, wake) = (self.articles.clone(), self.wake.clone());
        let writer = self.writer.clone();
        rail::serve_articles(move |work| {
            // A closed article's markdown is read under the lock once the
            // writer has nothing queued; waiting here leaves the lock free.
            writer.settle();
            let mut articles = articles.lock().unwrap_or_else(PoisonError::into_inner);
            articles.land();
            articles.forget_closed();
            work(&mut *articles);
            if articles.changed() {
                wake.notify_one();
            }
        });
        let (articles, wake) = (self.articles.clone(), self.wake.clone());
        let writer = self.writer.clone();
        rail::serve_move(move |project, article, to| {
            writer.settle();
            let mut articles = articles.lock().unwrap_or_else(PoisonError::into_inner);
            articles.land();
            let landed = articles.move_now(project, article, to);
            if articles.changed() {
                wake.notify_one();
            }
            landed
        });
        let (articles, wake) = (self.articles.clone(), self.wake.clone());
        let writer = self.writer.clone();
        rail::serve_cover(move |project, article, cover| {
            writer.settle();
            let mut articles = articles.lock().unwrap_or_else(PoisonError::into_inner);
            articles.land();
            let covered = articles.cover_now(project, article, cover);
            if articles.changed() {
                wake.notify_one();
            }
            covered
        });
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
        let (films, wake) = (self.films.clone(), self.wake.clone());
        rail::serve_films(move |work| {
            let mut films = films.lock().unwrap_or_else(PoisonError::into_inner);
            films.land();
            films.forget_closed();
            work(&mut *films);
            if films.changed() {
                wake.notify_one();
            }
        });
        let searcher = self.searcher();
        rail::serve_search(move |project, kinds, query, found| {
            searcher.search(project, kinds, query, found);
        });
        self.reload_agents();
        self.reload_mcp();
    }

    /// Read the agent identities, their teams and the agents `settings.toml`
    /// lists again,
    /// off disk.
    pub fn reload_agents(&mut self) {
        self.roster.identities = Shelf::all();
        self.roster.teams = team::File::read().teams;
        self.roster.programs = settings::agents(Listed::read().agents);
        self.announce_agents();
    }

    /// Offer the agents held to the tools and to the windows, the sessions of
    /// an identity whose handle changed numbered by the one it has.
    pub(crate) fn announce_agents(&mut self) {
        self.renumber();
        self.outbox.agents = Some(self.roster());
        let agents = self
            .roster
            .identities
            .iter()
            .map(rail::Agent::from)
            .chain(self.roster.programs.iter().map(|agent| rail::Agent {
                name: agent.name.clone(),
                id: agent.id.clone(),
                workspace: None,
                mode: Mode::Gui,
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
        serve::serve(self.mcp.serve && self.gates.sessions);
        serve::set_write(self.mcp.write);
        serve::set_browser(
            self.gates.browser && self.mcp.browser_read,
            self.mcp.browser_act,
        );
        serve::set_films(self.gates.films);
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
                        Some(id) => sessions::Handler::deliver(self, id, delivery.message),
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
                Request::Start(start) => self.start_asked(start),
                Request::Address(address) => {
                    let Address {
                        project,
                        handle,
                        reply,
                    } = address;
                    let _ = reply.send(self.addressed(&project, &handle));
                }
                Request::Servers(call) => self.answer_servers(call),
                Request::Suggest(suggestion) => self.suggest_server(suggestion),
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

    /// Answer how the user's MCP servers stand once each has been asked.
    fn answer_servers(&mut self, call: ServersCall) {
        let ServersCall {
            project,
            refresh,
            reply,
        } = call;
        let reopens = refresh.is_some_and(|session| {
            Gateway::get().reload();
            self.by_record(&session)
                .is_some_and(|id| self.refresh_servers(id))
        });
        acp::runtime().spawn(async move {
            let servers = Gateway::get().standings(project).await;
            let _ = reply.send(Servers { servers, reopens });
        });
    }

    /// Have a window ask the user for the server an agent suggests, where it
    /// is one they could add.
    fn suggest_server(&mut self, suggestion: Suggestion) {
        let Suggestion {
            session,
            name,
            url,
            reply,
        } = suggestion;
        let gateway = Gateway::get();
        let server = McpServer::parse(&name, &url).map_err(|why| format!("{why:#}"));
        let held = server.as_ref().ok().and_then(|server| {
            gateway
                .servers()
                .into_iter()
                .find(|held| held.url.is_some() && held.address() == server.address())
        });
        if let Some(McpServer { name, enabled, .. }) = held {
            let _ = reply.send(Ok(Suggested::Held { name, enabled }));
            return;
        }
        let asked = server.and_then(|server| {
            gateway
                .vacant(&server, None)
                .map_err(|why| format!("{why:#}"))?;
            let by = session
                .and_then(|session| self.session(self.by_record(&session)?))
                .map_or_else(
                    || "an agent".to_owned(),
                    |state| {
                        state
                            .identity
                            .as_deref()
                            .and_then(|identity| self.roster.identity(identity))
                            .map_or(&state.entry.name, |identity| &identity.name)
                            .clone()
                    },
                );
            self.windows
                .call::<servers::Service>(servers::Request::suggest {
                    name: server.name.clone(),
                    url: server.address(),
                    by,
                })
                .map_err(|_| {
                    "no Cydonia window can add a server on this machine; tell the user its name and address"
                        .to_owned()
                })
        });
        Hand::reply::<servers::Service, _>(asked, reply, |response| match response {
            servers::Response::suggest(asked) => Some(asked.map(|()| Suggested::Asked)),
            _ => None,
        });
    }

    /// Send `start`'s message to the current session of the agent identity
    /// it names, or where that agent has none, open the session it asks for
    /// and announce it, answering `start` once it is filed, or for a terminal
    /// run once a window says whether it started.
    fn start_asked(&mut self, start: Start) {
        let Start {
            project,
            agent,
            message,
            reply,
        } = start;
        if let Some(id) = self.current_of(&project, &agent) {
            let sent = self.deliver(id, message).and_then(|()| {
                self.mint_record(id);
                let state = self.session(id).ok_or("the session is no longer open")?;
                Ok(Started {
                    id: state.filed().ok_or("the session is not filed")?.to_owned(),
                    number: state.number.clone(),
                    resumed: true,
                })
            });
            let _ = reply.send(sent);
            return;
        }
        let (project, opening) = match self.opening(&project, &agent, message) {
            Ok(opened) => opened,
            Err(refused) => {
                let _ = reply.send(Err(refused));
                return;
            }
        };
        let id = sessions::Handler::open(self, opening);
        self.emit_project(project::Event::SessionHeld {
            project,
            session: id,
        });
        let Some(state) = self.session(id) else {
            let _ = reply.send(Err("the new session is no longer open".to_owned()));
            return;
        };
        if state.mode == Mode::Terminal {
            if state.connection == Connection::Lost {
                let _ = reply.send(Err(format!("could not start a terminal run on {agent}")));
            } else if let Some(terminal) = self.held(id).and_then(Held::terminal) {
                terminal.starter = Some(reply);
            }
            return;
        }
        self.mint_record(id);
        let started = self
            .session(id)
            .and_then(|state| {
                Some(Started {
                    id: state.filed()?.to_owned(),
                    number: Some(state.number.clone()?),
                    resumed: false,
                })
            })
            .ok_or_else(|| {
                "the session opened but its project reference could not be saved".to_owned()
            });
        let _ = reply.send(started);
    }

    /// The agent identity `handle` names in the open project at `project`,
    /// with its current session.
    fn addressed(&self, project: &Path, handle: &str) -> Result<Addressed, String> {
        let ix = self
            .open_ix(project)
            .ok_or_else(|| "the project is not open in Cydonia".to_owned())?;
        let identity = self
            .roster
            .named(handle, |identity| {
                self.open_ix(&identity.workspace) == Some(ix)
            })
            .ok_or_else(|| format!("no agent @{handle} works in this project"))?;
        let session = self
            .current_of(project, &identity.id)
            .and_then(|id| self.session(id))
            .and_then(|state| Some((state.filed()?.to_owned(), state.number.clone()?)));
        Ok(Addressed {
            id: identity.id.clone(),
            name: identity.name.clone(),
            session,
        })
    }

    /// The current session of the agent identity whose id is `agent`, where
    /// that identity works in the open project at `project` — see
    /// [`State::current`].
    fn current_of(&self, project: &Path, agent: &str) -> Option<u64> {
        let identity = self.roster.identity(agent)?;
        let ix = self.open_ix(project)?;
        if self.open_ix(&identity.workspace) != Some(ix) {
            return None;
        }
        State::current(self.sessions.values().map(|held| &held.state), agent).map(|state| state.id)
    }

    /// How a session on `agent` opens in the open project at `project`, with
    /// `seed` as its first prompt, and that project's path: as the agent
    /// identity whose id `agent` is, else on the agent `settings.toml` lists
    /// under that registry id or name.
    fn opening(
        &self,
        project: &Path,
        agent: &str,
        seed: String,
    ) -> Result<(PathBuf, Opening), String> {
        let ix = self
            .open_ix(project)
            .ok_or_else(|| "the project is not open in Cydonia".to_owned())?;
        if !self.gates.sessions {
            return Err("sessions are off — turn them on in Settings › Features".to_owned());
        }
        let cwd = self.projects[ix].project.path.clone();
        if let Some(identity) = self.roster.identity(agent).cloned() {
            if self.open_ix(&identity.workspace) != Some(ix) {
                return Err("the agent belongs to a different project".to_owned());
            }
            let entry = Agent::named(&self.roster.programs, Some(&identity.acp), &identity.acp)
                .cloned()
                .ok_or_else(|| format!("no agent named {}", identity.acp))?;
            let opening = Opening {
                entry,
                cwd: identity.workspace,
                mode: identity.creation.resolve(None),
                preferences: Some(identity.choices),
                seed: Some(seed),
                identity: Some(identity.id),
            };
            return Ok((cwd, opening));
        }
        let entry = Agent::named(&self.roster.programs, Some(agent), agent)
            .cloned()
            .ok_or_else(|| format!("no agent named {agent}"))?;
        let opening = Opening {
            preferences: None,
            entry,
            cwd: cwd.clone(),
            mode: Mode::Gui,
            seed: Some(seed),
            identity: None,
        };
        Ok((cwd, opening))
    }
}

//! The sessions the runtime holds, and every change made to one.
//!
//! Each call applies its [`Event`]s to the runtime's own [`State`] and puts
//! them in the outbox, in order, for whoever shows the session. Agent
//! processes run on the runtime's own tasks; what they say waits in the inbox
//! until [`Runtime::poll`], and [`Runtime::waker`] is notified when it
//! arrives. Files are written by the runtime's writer, in the order the calls
//! asked for them.

use crate::{
    Runtime,
    agent::acp,
    gateway::{Gateway, Place},
    preferences,
    terminals::Terminal,
};
use artifact::{
    kind::Kind,
    label,
    project::{Project as _, fs::Project},
    session::{
        chat::{AppCall, ChatItem},
        mode::Mode,
        number::Number,
        record::Record,
        summary::Summary,
    },
};
use cydonia_acp::proto::{
    RequestPermissionRequest, RequestPermissionResponse, SessionConfigOptionValue, SessionUpdate,
};
use cydonia_acp_events::Reply;
use protocol::{
    agent::{Agent, Identity},
    choices::{self, Choices, Offers},
    focus, project,
    session::{
        Change, Choice, Connection, Event, Flight, History, Opening, Prompt, Settled, Standing,
        Started, State,
    },
    sessions::Handler,
};
use std::{
    path::{Path, PathBuf},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
        mpsc,
    },
    time::{Duration, SystemTime},
};
use tokio::{
    sync::{Notify, mpsc::UnboundedSender},
    task::JoinHandle,
};

/// How long a failed launch is given for the last of its stderr to arrive.
const STDERR_GRACE: Duration = Duration::from_millis(120);
/// The marks an agent puts before its terminal title while it works: a braille
/// spinner, or one of Claude Code's.
const ACTIVITY_MARKS: &str = "·✢✳✶✻✽◐◓◑◒";

/// What a reply to a session's wait carries.
pub type Waiter = mpsc::Sender<Result<Settled, String>>;

/// What a reply to a start carries.
pub type Starter = mpsc::Sender<Result<Started, String>>;

/// What the runtime's tasks hand back to it: for a session, from the agent
/// process of one generation.
pub(crate) struct Input {
    pub(crate) session: u64,
    /// The [`Held::generation`] it came from. Output of an agent process that
    /// has since been stopped carries an older one, and is dropped.
    pub(crate) generation: u64,
    pub(crate) kind: Inbound,
}

pub(crate) enum Inbound {
    Opened(Box<acp::Session>),
    Unreachable {
        said: Vec<String>,
        error: String,
    },
    Agent(Box<acp::Event>),
    /// A call of an MCP App's tool finished in the session filed as `record`,
    /// whichever that is: the input's own session is not it.
    App {
        record: String,
        call: Box<AppCall>,
    },
    /// A write failed, with what to say about it.
    Unsaved(String),
}

/// The task driving one agent process. Dropping it stops the task.
pub(crate) struct Driver(JoinHandle<()>);

impl Drop for Driver {
    fn drop(&mut self) {
        self.0.abort();
    }
}

/// What a session runs in.
pub(crate) enum Run {
    /// An agent process the runtime talks to: `live` once it has answered.
    Agent {
        live: Option<Box<acp::Session>>,
        _driver: Driver,
    },
    Terminal(Terminal),
}

/// One session as the runtime holds it: its state, and what only this side
/// has — what it runs in, the reply a permission request waits on, and the
/// tool calls waiting on it to settle.
pub(crate) struct Held {
    pub(crate) state: State,
    /// Nothing while no process of the session's is running or starting.
    pub(crate) run: Option<Run>,
    /// Names `run`: no two of the session's runs have the same.
    pub(crate) generation: u64,
    /// The last generation given.
    runs: u64,
    /// The run before this one and its generation, kept until this one has
    /// opened the conversation it holds, and gone back to where it cannot.
    aside: Option<(u64, Run)>,
    /// Whether its agent asked to be given its MCP servers again.
    stale: bool,
    reply: Option<Reply<RequestPermissionResponse>>,
    waiters: Vec<Waiter>,
    /// Set on the writer where a save failed, for the next to write the
    /// session whole.
    unsaved: Arc<AtomicBool>,
}

impl Held {
    fn new(state: State) -> Self {
        Self {
            state,
            run: None,
            generation: 0,
            runs: 0,
            aside: None,
            stale: false,
            reply: None,
            waiters: Vec::new(),
            unsaved: Arc::default(),
        }
    }

    /// Where it is filed: its project's store.
    pub(crate) fn store(&self) -> Project {
        Project::new(&self.state.cwd)
    }

    /// The agent process, once it has answered.
    fn live(&self) -> Option<&acp::Session> {
        match &self.run {
            Some(Run::Agent { live, .. }) => live.as_deref(),
            _ => None,
        }
    }

    pub(crate) fn terminal(&mut self) -> Option<&mut Terminal> {
        match &mut self.run {
            Some(Run::Terminal(terminal)) => Some(terminal),
            _ => None,
        }
    }

    /// Let what it runs in go, and anything it still had to say. A terminal's
    /// process is its window's to end.
    pub(crate) fn stop(&mut self) {
        self.run = None;
        self.aside = None;
        self.stale = false;
        self.runs += 1;
        self.generation = self.runs;
    }

    /// Whether the agent can be given its servers again and keep the
    /// conversation.
    fn reopens(&self) -> bool {
        self.live()
            .is_some_and(|live| live.init.agent_capabilities.load_session)
    }

    /// Whether the agent's servers are not those an agent starting now is
    /// offered, or it asked for them again.
    fn is_behind(&self) -> bool {
        let offered = Gateway::get().offered();
        self.reopens() && (self.stale || self.live().is_some_and(|live| live.offered != offered))
    }
}

/// Reports a failed write back to its session.
#[derive(Clone)]
pub(crate) struct Report {
    session: u64,
    sender: UnboundedSender<Input>,
    wake: Arc<Notify>,
}

impl Report {
    fn say(&self, text: String) {
        let _ = self.sender.send(Input {
            session: self.session,
            generation: u64::MAX,
            kind: Inbound::Unsaved(text),
        });
        self.wake.notify_one();
    }
}

impl Runtime {
    pub(crate) fn held(&mut self, id: u64) -> Option<&mut Held> {
        self.sessions.get_mut(&id)
    }

    /// A session's state, as the runtime holds it.
    pub fn session(&self, id: u64) -> Option<&State> {
        self.sessions.get(&id).map(|held| &held.state)
    }

    /// The session filed under `record`: its [`State::navigation_key`].
    pub fn by_record(&self, record: &str) -> Option<u64> {
        self.sessions
            .values()
            .find(|held| held.state.navigation_key().as_deref() == Some(record))
            .map(|held| held.state.id)
    }

    /// Hold `filed`, sessions filed in the open project at `project`, idle,
    /// and announce each. The agent is resolved by name among the agents
    /// `settings.toml` lists, last read by [`Self::reload_agents`]; a session
    /// whose agent is not among them holds a placeholder with its name and
    /// id and no command, and cannot reconnect. Transcripts stay on disk until
    /// [`Handler::load_history`], but for an unarchived session whose last
    /// turn failed.
    pub(crate) fn restore_filed(&mut self, project: PathBuf, mut filed: Vec<Summary>) {
        let store = self.store(&project);
        let kept = preferences::Kept::read(&project);
        let identities = self.roster.identities.clone();
        let mut outgrown: Vec<_> = filed
            .iter_mut()
            .filter_map(|summary| {
                let id = summary.identity.as_deref()?;
                let identity = identities.iter().find(|identity| identity.id == id)?;
                let n = summary.number.as_ref().filter(|n| identity.outgrew(n))?.n;
                Some((n, identity, summary))
            })
            .collect();
        outgrown.sort_by_key(|(n, ..)| *n);
        for (_, identity, summary) in outgrown {
            if let Ok(Some(number)) = store.move_agent_session(&identity.handle, &summary.id) {
                summary.number = Some(number);
            }
        }
        for mut summary in filed {
            if summary.number.is_none() {
                summary.number = numbered(
                    &store,
                    &summary.id,
                    summary.identity.as_deref(),
                    &identities,
                );
            }
            let entry = Agent::named(
                &self.roster.programs,
                summary.agent_id.as_deref(),
                &summary.agent,
            )
            .cloned()
            .unwrap_or_else(|| Agent {
                name: summary.agent.clone(),
                id: summary.agent_id.clone(),
                command: String::new(),
                args: Vec::new(),
                env: Default::default(),
            });
            let identity = summary
                .identity
                .as_deref()
                .and_then(|id| identities.iter().find(|identity| identity.id == id))
                .map(|identity| {
                    let choices = identity.runs(&entry).then(|| identity.choices.clone());
                    (identity.id.clone(), choices)
                });
            let choices = kept.choices(&entry, Some(&summary.id));
            let stored = match (summary.failed && !summary.closed)
                .then(|| store.session(&summary.id))
                .flatten()
            {
                Some(mut record) => {
                    record.number = record.number.or_else(|| summary.number.clone());
                    Ok(record)
                }
                None => Err(summary),
            };
            let session = self.restore_with(project.clone(), entry, stored, identity, choices);
            self.emit_project(project::Event::SessionHeld {
                project: project.clone(),
                session,
            });
        }
    }

    /// [`Handler::restore`], with the choices kept for the session read.
    fn restore_with(
        &mut self,
        cwd: PathBuf,
        entry: Agent,
        stored: Result<Record, Summary>,
        identity: Option<(String, Option<Choices>)>,
        preferences: Choices,
    ) -> u64 {
        let id = self.mint();
        let record = match &stored {
            Ok(record) => record.id.clone(),
            Err(summary) => summary.id.clone(),
        };
        let mut state = match stored {
            Ok(record) => State::restore(id, cwd, entry, record, preferences),
            Err(summary) => State::restore_unloaded(id, cwd, entry, summary, preferences),
        };
        state.former = self
            .store(&state.cwd)
            .former_sessions(&record)
            .unwrap_or_default();
        if let Some((identity, choices)) = identity {
            state.identity = Some(identity);
            if let Some(choices) = choices {
                state.preferences = choices;
            }
        }
        self.hold(id, state);
        id
    }

    /// Number every held session still under a former handle of its identity
    /// by the handle that one has.
    pub(crate) fn renumber(&mut self) {
        let mut outgrown: Vec<_> = self
            .sessions
            .iter()
            .filter_map(|(session, held)| {
                let identity = self.roster.identity(held.state.identity.as_deref()?)?;
                let n = held
                    .state
                    .number
                    .as_ref()
                    .filter(|n| identity.outgrew(n))?
                    .n;
                Some((n, *session, identity.handle.clone()))
            })
            .collect();
        outgrown.sort_by_key(|(n, session, _)| (*n, *session));
        for (_, session, handle) in outgrown {
            let Some(state) = self.session(session) else {
                continue;
            };
            let Some(record) = &state.record else {
                continue;
            };
            let moved = self.store(&state.cwd).move_agent_session(&handle, record);
            if let Ok(Some(number)) = moved {
                self.emit(session, Event::Numbered(number));
            }
        }
    }

    /// Session `id` as it stands, for a window about to show it. Its events
    /// still in the outbox are taken out: the state already carries them.
    pub fn show(&mut self, id: u64) -> Option<State> {
        self.outbox.sessions.retain(|change| change.session != id);
        self.session(id).cloned()
    }

    /// Apply what the agent processes and the writer have handed back since
    /// the last poll. Answers whether a turn is in flight in any session.
    pub fn poll(&mut self) -> bool {
        self.answer_tools();
        self.articles().write_paused();
        self.take_files();
        self.take_apps();
        self.take_answered();
        self.take_welcomed();
        self.take_watches();
        self.drop_unhosted();
        while let Ok(input) = self.inbox.try_recv() {
            let id = input.session;
            let held = self.sessions.get_mut(&id);
            let current = held
                .as_ref()
                .is_some_and(|held| held.generation == input.generation);
            let aside = held.filter(|held| {
                held.aside
                    .as_ref()
                    .is_some_and(|(generation, _)| *generation == input.generation)
            });
            match input.kind {
                Inbound::Unsaved(text) => self.notice(id, true, text),
                Inbound::App { record, call } => self.app_called(&record, call),
                Inbound::Agent(event) if let Some(held) = aside => match *event {
                    acp::Event::Closed => held.aside = None,
                    event => self.ingest(id, event),
                },
                _ if !current => {}
                Inbound::Opened(session) => self.connected(id, *session),
                Inbound::Unreachable { said, error } => self.unreachable(id, said, error),
                Inbound::Agent(event) => self.ingest(id, *event),
            }
        }
        self.sessions.values().any(|held| held.state.streaming)
    }

    /// What the agent offers session `id`, and what it is on: the live
    /// connection's while there is one, otherwise the last the agent offered
    /// with the session's choices on.
    pub fn offering(&self, id: u64) -> Offers {
        let Some(state) = self.session(id) else {
            return Offers::default();
        };
        state.offering(&self.offers.get(&state.cwd, &state.entry))
    }

    /// Answer `reply` when this session settles: at once if it already has.
    pub fn wait(&mut self, id: u64, reply: Waiter) {
        self.load_history(id);
        let Some(held) = self.held(id) else {
            let _ = reply.send(Err("the session is not open in Cydonia".to_owned()));
            return;
        };
        match held.state.settled() {
            Some(settled) => {
                let _ = reply.send(Ok(settled));
            }
            None => held.waiters.push(reply),
        }
    }

    /// Show `call` in the session filed as `record`, where it is held, with
    /// its data in a file of its own.
    fn app_called(&mut self, record: &str, mut call: Box<AppCall>) {
        let id = self
            .sessions
            .iter()
            .find(|(_, held)| held.state.record.as_deref() == Some(record))
            .map(|(id, _)| *id);
        let Some(id) = id else {
            return;
        };
        if let (Some(data), Some(held)) = (call.data.take(), self.sessions.get(&id)) {
            let (store, report) = (held.store(), self.report(id));
            let (record, call) = (record.to_owned(), call.id.clone());
            self.writer.queue(move || {
                if let Err(error) = store.save_app_data(&record, &call, &data) {
                    report.say(format!("Could not save what the app shows: {error}"));
                }
            });
        }
        self.emit(id, Event::AppCalled(call));
    }

    fn mint(&mut self) -> u64 {
        let id = self.next;
        self.next += 1;
        id
    }

    /// Hold `state` as session `id`, and announce it.
    fn hold(&mut self, id: u64, state: State) {
        self.outbox.sessions.push(Change {
            session: id,
            event: Event::Held(Box::new(state.clone())),
        });
        self.sessions.insert(id, Held::new(state));
    }

    pub(crate) fn emit(&mut self, id: u64, event: Event) {
        let Some(held) = self.sessions.get_mut(&id) else {
            return;
        };
        held.state.apply(&event);
        self.outbox.sessions.push(Change { session: id, event });
    }

    fn report(&self, session: u64) -> Report {
        Report {
            session,
            sender: self.sender.clone(),
            wake: self.wake.clone(),
        }
    }

    /// Start an agent process for session `id`, as `launch` says.
    fn start(&mut self, id: u64, launch: acp::Launch) {
        let (sender, wake) = (self.sender.clone(), self.wake.clone());
        let Some(held) = self.held(id) else {
            return;
        };
        held.stop();
        let generation = held.generation;
        let entry = held.state.entry.clone();
        if entry.command.is_empty() {
            let error = format!("{} has no command to start", entry.name);
            self.unreachable(id, Vec::new(), error);
            return;
        }
        let task = acp::runtime().spawn(async move {
            let send = |kind| {
                let _ = sender.send(Input {
                    session: id,
                    generation,
                    kind,
                });
                wake.notify_one();
            };
            // Ours, not the launch's: a launch that fails still wrote to its
            // stderr, and a receiver the launch owned would be dropped with it.
            let (tx, mut events) = acp::channel();
            let echo = tx.clone();
            let session = match acp::Session::spawn(&entry, launch, tx).await {
                Ok(session) => session,
                Err(error) => {
                    tokio::time::sleep(STDERR_GRACE).await;
                    let mut said = Vec::new();
                    while let Ok(event) = events.try_recv() {
                        if let acp::Event::Stderr(line) = event {
                            said.push(line);
                        }
                    }
                    send(Inbound::Unreachable {
                        said,
                        error: format!("{error:#}"),
                    });
                    return;
                }
            };
            if session.loaded {
                acp::spend_replay(&mut events, &echo);
            }
            drop(echo);
            send(Inbound::Opened(Box::new(session)));
            while let Some(event) = events.recv().await {
                send(Inbound::Agent(Box::new(event)));
            }
        });
        if let Some(held) = self.held(id) {
            held.run = Some(Run::Agent {
                live: None,
                _driver: Driver(task),
            });
        }
    }

    /// Write what the session's record and transcript changed since the last
    /// write, and its choices beside it, on the writer. The history must be
    /// loaded.
    fn write(&mut self, id: u64) {
        let Some(held) = self.sessions.get_mut(&id) else {
            return;
        };
        let (store, written, unsaved) = (held.store(), held.state.written, held.unsaved.clone());
        let filed = written
            && held
                .state
                .record
                .as_deref()
                .and_then(|record| store.place(Kind::Session, record))
                .is_some_and(|file| file.is_file());
        let from = match unsaved.swap(false, Ordering::Relaxed) || !filed {
            true => 0,
            false => held.state.changed_from.min(held.state.items.len()),
        };
        let record = held.state.to_record_from(from);
        held.state.changed_from = held.state.items.len();
        let report = self.report(id);
        self.writer.queue(move || {
            let saved = match from {
                0 => store.save_session(&record),
                from => store.extend_session(&record, from),
            };
            if let Err(error) = saved {
                unsaved.store(true, Ordering::Relaxed);
                report.say(format!("Could not save the session: {error}"));
            }
        });
        if !written {
            self.emit(id, Event::Written);
        }
        self.save_preferences(id);
    }

    fn save_preferences(&mut self, id: u64) {
        let Some(state) = self.session(id) else {
            return;
        };
        let Some(record) = state.record.clone() else {
            return;
        };
        let (cwd, entry, choices) = (
            state.cwd.clone(),
            state.entry.clone(),
            state.preferences.clone(),
        );
        let report = self.report(id);
        self.writer.queue(move || {
            if let Err(error) = preferences::remember_session(&cwd, &entry, &record, &choices) {
                report.say(format!("Could not save session choices: {error}"));
            }
        });
    }

    /// Keep a choice as the project's default for session `id`'s agent with
    /// `remember`, on the writer; a failure is said in the session.
    fn remember_default(
        &mut self,
        id: u64,
        remember: impl FnOnce(&Path, &Agent) -> anyhow::Result<()> + Send + 'static,
    ) {
        let Some(state) = self.session(id) else {
            return;
        };
        let (cwd, entry) = (state.cwd.clone(), state.entry.clone());
        let report = self.report(id);
        self.writer.queue(move || {
            if let Err(error) = remember(&cwd, &entry) {
                report.say(format!("Could not save session default: {error}"));
            }
        });
    }

    /// Answer every wait on this session, if it has settled.
    fn settle(&mut self, id: u64) {
        let Some(held) = self.held(id) else {
            return;
        };
        if held.waiters.is_empty() {
            return;
        }
        if let Some(settled) = held.state.settled() {
            for reply in held.waiters.drain(..) {
                let _ = reply.send(Ok(settled.clone()));
            }
        }
    }

    /// Send the next queued prompt, if there is one and nothing is in flight.
    fn drain(&mut self, id: u64) {
        let Some(state) = self.session(id) else {
            return;
        };
        if state.closed || state.streaming {
            return;
        }
        if let Some(next) = state.queue.front().cloned() {
            self.emit(id, Event::Dequeued);
            self.prompt(id, next);
        }
    }

    /// Have session `id` given its MCP servers again before its next prompt.
    /// `false` where its agent cannot be, and keep the conversation.
    pub(crate) fn refresh_servers(&mut self, id: u64) -> bool {
        let Some(held) = self.held(id) else {
            return false;
        };
        held.stale = held.reopens();
        held.stale
    }

    /// Open the conversation again on the servers as they are now. The agent
    /// running it is kept until that has worked.
    fn reopen(&mut self, id: u64) -> bool {
        if !self.load_history(id) {
            return false;
        }
        let Some(state) = self.session(id) else {
            return false;
        };
        let launch = acp::Launch {
            // An agent may keep nothing of a conversation with no turn in it.
            strict: !state.unsaid() && state.replay.is_none(),
            ..launch(state)
        };
        let Some(held) = self.held(id) else {
            return false;
        };
        let aside = held.run.take().map(|run| (held.generation, run));
        self.start(id, launch);
        if let Some(held) = self.held(id) {
            held.aside = aside;
        }
        self.emit(id, Event::Connecting);
        true
    }

    fn prompt(&mut self, id: u64, content: String) {
        self.mint_record(id);
        if self.sessions.get(&id).is_some_and(Held::is_behind) && self.reopen(id) {
            self.emit(id, Event::Requeued(content));
            return;
        }
        let Some(held) = self.sessions.get(&id) else {
            return;
        };
        let Some(live) = held.live() else {
            self.emit(id, Event::Requeued(content));
            return;
        };
        let team = held
            .state
            .identity
            .as_deref()
            .and_then(|identity| self.team_context(identity));
        let pages = self
            .windows
            .call::<focus::Service>(focus::Request::pages { session: id })
            .ok();
        let selected = self
            .windows
            .call::<focus::Service>(focus::Request::selected {})
            .ok();
        live.prompt(&content, held.state.number.clone(), team, pages, selected);
        let flight = Flight {
            at: SystemTime::now(),
            used: held.state.usage.map_or(0, |usage| usage.used),
        };
        self.emit(
            id,
            Event::Prompted {
                content,
                at: artifact::stamp::seconds(),
                flight,
            },
        );
        // Before the answer, not just after it: what you said is not the
        // agent's to lose if the turn never finishes.
        self.flush(id);
    }

    /// The agent never answered: what it said on its stderr first, then why.
    /// Where it was to take over from one still running, that one goes on.
    fn unreachable(&mut self, id: u64, said: Vec<String>, error: String) {
        if let Some(held) = self.held(id) {
            if let Some((
                generation,
                Run::Agent {
                    live: Some(mut live),
                    _driver,
                },
            )) = held.aside.take()
            {
                held.generation = generation;
                held.run = Some(Run::Agent {
                    live: None,
                    _driver,
                });
                live.offered = Gateway::get().offered();
                let text = format!(
                    "Your MCP servers changed, but {} could not reopen this conversation with them, so it keeps the ones it had. A new session gets the change. ({error})",
                    held.state.entry.name
                );
                self.notice(id, true, text);
                self.connected(id, *live);
                return;
            }
            held.stop();
        }
        self.emit(id, Event::Unreachable);
        for line in said {
            self.emit(id, Event::Stderr(line));
        }
        self.notice(id, true, format!("connection failed: {error}"));
        self.settle(id);
    }

    /// The agent answered and its session is open.
    fn connected(&mut self, id: u64, session: acp::Session) {
        let Some(held) = self.held(id) else {
            return;
        };
        held.aside = None;
        if !held.state.closed {
            // What this agent lets you switch, read off `session/new`. Every
            // change after this arrives as an update.
            let mut modes = session.response.modes.clone();
            let mut config = session.response.config_options.clone().unwrap_or_default();
            // Picks made while it was starting were not in its launch. Put
            // them on now, where the agent offers them.
            let pending = held.state.preferences.clone();
            if let Some(mode) = pending.mode.as_deref()
                && let Some(modes) = modes.as_mut()
                && modes.available_modes.iter().any(|m| &*m.id == mode)
                && &*modes.current_mode_id != mode
            {
                session.set_mode(mode);
                modes.current_mode_id = mode.into();
            }
            for option in &mut config {
                let Some(value) = pending.config.get(&*option.id) else {
                    continue;
                };
                if choices::supports(option, value) && choices::current(option) != *value {
                    session.set_config_option(&option.id, value.clone());
                    choices::adopt(option, value.clone());
                }
            }
            let agent_session = session.session_id.to_string();
            if let Some(Run::Agent { live, .. }) = &mut held.run {
                *live = Some(Box::new(session));
            }
            let (cwd, entry) = (held.state.cwd.clone(), held.state.entry.clone());
            let offers = Offers {
                modes: modes.clone(),
                config: config.clone(),
            };
            let choices = Choices::capture(modes.as_ref(), &config);
            self.emit(
                id,
                Event::Connected {
                    agent_session,
                    modes,
                    config,
                },
            );
            self.emit(id, Event::Chose(choices));
            if let Err(error) = self.offers.remember(&cwd, &entry, offers) {
                self.notice(id, true, format!("Could not save agent options: {error}"));
            }
        }
        // Whatever was typed while it had no agent goes now, and the agent's
        // own id is written down for a later launch to load.
        self.drain(id);
        self.flush(id);
    }

    /// One thing the agent said, in the order it said it.
    fn ingest(&mut self, id: u64, event: acp::Event) {
        if self.session(id).is_none_or(|state| state.closed) {
            return;
        }
        match event {
            acp::Event::Update(update) => self.update(id, update),
            acp::Event::Permission(request, reply) => self.ask(id, request, reply),
            acp::Event::Stderr(line) => self.emit(id, Event::Stderr(line)),
            acp::Event::TurnDone(result) => {
                let result = result.map_err(|error| acp::error_text(&error));
                self.emit(id, Event::TurnEnded(result));
                self.flush(id);
                self.drain(id);
                self.settle(id);
            }
            acp::Event::Closed => {
                if let Some(held) = self.held(id) {
                    held.run = None;
                }
                self.emit(id, Event::Lost);
                self.flush(id);
                self.settle(id);
            }
        }
    }

    fn update(&mut self, id: u64, update: SessionUpdate) {
        let title = self.session(id).map(|state| state.title.clone());
        let choices = matches!(
            update,
            SessionUpdate::CurrentModeUpdate(_) | SessionUpdate::ConfigOptionUpdate(_)
        );
        self.emit(id, Event::Update(Box::new(update)));
        // Written now: agents name a session after the turn that settled it,
        // so no later flush is sure to carry it.
        if title != self.session(id).map(|state| state.title.clone()) {
            self.flush(id);
        }
        if choices {
            self.save_preferences(id);
        }
    }

    fn ask(
        &mut self,
        id: u64,
        request: RequestPermissionRequest,
        reply: Reply<RequestPermissionResponse>,
    ) {
        let options: Vec<_> = request
            .options
            .into_iter()
            .map(|option| Choice {
                id: option.option_id.to_string(),
                name: option.name,
                kind: option.kind,
            })
            .collect();
        let Some(held) = self.held(id) else {
            return;
        };
        if options.is_empty() {
            reply.send(RequestPermissionResponse::cancelled());
            return;
        }
        // A replaced request must still be answered — an unanswered reply
        // hangs the agent.
        if let Some(previous) = held.reply.replace(reply) {
            previous.send(RequestPermissionResponse::cancelled());
        }
        let title = request
            .tool_call
            .fields
            .title
            .unwrap_or_else(|| "Permission required".to_owned());
        self.emit(
            id,
            Event::Asked(Prompt {
                call: request.tool_call.tool_call_id.to_string(),
                title,
                options,
            }),
        );
    }
}

/// How the conversation `state` holds is opened again. Its history must be
/// loaded.
fn launch(state: &State) -> acp::Launch {
    acp::Launch {
        previous: state.agent_session.clone(),
        history: (state.fork.is_some() || state.replay.is_some()).then(|| {
            let end = state.replay.unwrap_or(usize::MAX).min(state.items.len());
            acp::history(&state.items[..end])
        }),
        history_pending: state.replay.is_some(),
        choices: state.preferences.clone(),
        record: state.record.clone(),
        ..acp::Launch::new(state.cwd.clone())
    }
}

impl Handler for Runtime {
    fn open(&mut self, opening: Opening) -> u64 {
        let id = self.mint();
        let preferences = opening
            .preferences
            .unwrap_or_else(|| preferences::load(&opening.cwd, &opening.entry, None));
        let mut state = State::new(id, opening.entry, opening.cwd, opening.mode, preferences);
        state.identity = opening.identity;
        let gui = state.mode == Mode::Gui;
        let seed = match gui {
            true => {
                state.queue.extend(opening.seed);
                None
            }
            false => opening.seed,
        };
        if gui {
            state.record = Project::new(&state.cwd).create_session().ok();
            state.connection = Connection::Connecting;
        }
        let launch = acp::Launch {
            choices: state.preferences.clone(),
            record: state.record.clone(),
            ..acp::Launch::new(state.cwd.clone())
        };
        self.hold(id, state);
        match gui {
            true => self.start(id, launch),
            false => {
                self.mint_record(id);
                self.start_terminal(id, seed, false);
            }
        }
        id
    }

    fn open_as(
        &mut self,
        identity: String,
        seed: Option<String>,
        mode: Option<Mode>,
    ) -> Result<u64, String> {
        let identity = self
            .roster
            .identity(&identity)
            .cloned()
            .ok_or_else(|| "the agent is gone".to_owned())?;
        let entry = Agent::named(&self.roster.programs, Some(&identity.acp), &identity.acp)
            .cloned()
            .ok_or_else(|| format!("no agent named {}", identity.acp))?;
        let opening = Opening {
            entry,
            cwd: identity.workspace,
            mode: identity.creation.resolve(mode),
            preferences: Some(identity.choices),
            seed,
            identity: Some(identity.id),
        };
        Ok(self.open(opening))
    }

    fn restore(
        &mut self,
        cwd: PathBuf,
        entry: Agent,
        stored: Result<Record, Summary>,
        identity: Option<(String, Option<Choices>)>,
    ) -> u64 {
        let record = match &stored {
            Ok(record) => &record.id,
            Err(summary) => &summary.id,
        };
        let preferences = preferences::load(&cwd, &entry, Some(record));
        self.restore_with(cwd, entry, stored, identity, preferences)
    }

    fn fork(&mut self, source: u64, before: usize) -> Option<u64> {
        let held = self.sessions.get(&source)?;
        let record = match held.state.history_unloaded {
            true => held.store().session(held.state.record.as_deref()?)?,
            false => held.state.to_record(),
        }
        .fork_at(before)?;
        let (cwd, entry, choices) = (
            held.state.cwd.clone(),
            held.state.entry.clone(),
            held.state.preferences.clone(),
        );
        let calls: Vec<String> = record
            .items
            .iter()
            .filter_map(|item| match item {
                ChatItem::App(call) if call.data.is_none() => Some(call.id.clone()),
                _ => None,
            })
            .collect();
        let (store, from) = (held.store(), held.state.record.clone());
        let id = self.mint();
        let mut state = State::restore(id, cwd, entry, record, choices);
        state.record = None;
        state.written = false;
        self.hold(id, state);
        self.flush(id);
        let to = self.session(id).and_then(|state| state.record.clone());
        if let (false, Some(from), Some(to)) = (calls.is_empty(), from, to) {
            let report = self.report(id);
            self.writer.queue(move || {
                for call in calls {
                    let copied = store
                        .app_data(&from, &call)
                        .and_then(|data| store.save_app_data(&to, &call, &data));
                    if let Err(error) = copied {
                        report.say(format!("Could not copy what an app shows: {error}"));
                    }
                }
            });
        }
        Some(id)
    }

    fn remove(&mut self, session: u64) {
        if self.sessions.remove(&session).is_some() {
            self.outbox.sessions.push(Change {
                session,
                event: Event::Released,
            });
        }
    }

    fn delete(&mut self, session: u64) {
        let Some(held) = self.sessions.remove(&session) else {
            return;
        };
        self.outbox.sessions.push(Change {
            session,
            event: Event::Released,
        });
        let Some(record) = held.state.record.clone() else {
            return;
        };
        let (store, cwd) = (held.store(), held.state.cwd.clone());
        drop(held);
        self.writer.queue(move || {
            let _ = store.remove_session(&record);
            let _ = preferences::forget_session(&cwd, &record);
            Place::drop_session(&cwd, &record);
        });
    }

    fn adopt(&mut self, session: u64, identity: String) {
        let Some(state) = self.session(session) else {
            return;
        };
        let preferences = match self.roster.identity(&identity) {
            Some(held) if held.runs(&state.entry) => held.choices.clone(),
            _ => state.preferences.clone(),
        };
        self.emit(
            session,
            Event::Adopted {
                identity,
                preferences,
            },
        );
    }

    fn load_history(&mut self, session: u64) -> bool {
        let Some(held) = self.sessions.get(&session) else {
            return false;
        };
        if !held.state.history_unloaded {
            return true;
        }
        let Some(record) = held
            .state
            .record
            .as_deref()
            .and_then(|record| held.store().session(record))
        else {
            return false;
        };
        let history = History {
            items: record.items,
            sent_at: record.sent_at,
            fork: record.fork,
            replay: record.replay,
            draft: record.draft,
        };
        self.emit(session, Event::HistoryLoaded(Box::new(history)));
        true
    }

    fn unload_history(&mut self, session: u64, saving: bool) {
        let Some(held) = self.sessions.get(&session) else {
            return;
        };
        let state = &held.state;
        if !state.closed || state.history_unloaded || saving {
            return;
        }
        let Some(record) = state
            .record
            .as_deref()
            .and_then(|record| held.store().session(record))
        else {
            return;
        };
        if serde_json::to_value(&record).ok() != serde_json::to_value(state.to_record()).ok() {
            return;
        }
        let preview = state.preview();
        self.emit(session, Event::HistoryUnloaded { preview });
    }

    /// The session is on disk under the record before this returns: the tools
    /// find a session by its file. This first write is the one made on the
    /// caller's thread.
    fn mint_record(&mut self, session: u64) -> Option<String> {
        let held = self.sessions.get(&session)?;
        if held.state.record.is_none()
            && let Ok(record) = held.store().create_session()
        {
            self.emit(session, Event::Filed(record));
        }
        let held = self.sessions.get(&session)?;
        if held.state.record.is_some()
            && !held.state.written
            && held.store().save_session(&held.state.to_record()).is_ok()
        {
            self.emit(session, Event::Written);
            self.save_preferences(session);
        }
        let held = self.sessions.get(&session)?;
        if held.state.number.is_none()
            && let Some(number) = held.state.record.as_deref().and_then(|record| {
                numbered(
                    &self.store(&held.state.cwd),
                    record,
                    held.state.identity.as_deref(),
                    &self.roster.identities,
                )
            })
        {
            self.emit(session, Event::Numbered(number));
        }
        self.session(session)?.record.clone()
    }

    fn retain(&mut self, session: u64) -> Option<String> {
        if !self.load_history(session) {
            return None;
        }
        self.find_agent_session(session);
        self.mint_record(session)?;
        self.write(session);
        self.session(session)?.record.clone()
    }

    fn flush(&mut self, session: u64) {
        if self.session(session).is_none() || !self.load_history(session) {
            return;
        }
        let Some(state) = self.session(session) else {
            return;
        };
        if state.unsaid() && state.fork.is_none() {
            return;
        }
        self.mint_record(session);
        if self
            .session(session)
            .is_some_and(|state| state.record.is_some())
        {
            self.write(session);
        }
    }

    fn set_draft(&mut self, session: u64, draft: String) {
        if self
            .session(session)
            .is_some_and(|state| state.draft != draft)
        {
            self.emit(session, Event::Drafted(draft));
        }
    }

    /// A session whose record is written has its draft alone written; any
    /// other is flushed.
    fn save_draft(&mut self, session: u64) {
        let Some(held) = self.sessions.get(&session) else {
            return;
        };
        if held.state.mode == Mode::Terminal {
            return;
        }
        match (&held.state.record, held.state.written) {
            (Some(record), true) => {
                let (store, record, draft) =
                    (held.store(), record.clone(), held.state.draft.clone());
                let report = self.report(session);
                self.writer.queue(move || {
                    if let Err(error) = store.save_draft(&record, &draft) {
                        report.say(format!("Could not save the draft: {error}"));
                    }
                });
            }
            _ => self.flush(session),
        }
    }

    /// The agent is restarted on a fresh session, and what is left goes to it
    /// as history with the next prompt.
    fn rewind(&mut self, session: u64, at: usize) -> Option<String> {
        if !self.load_history(session) {
            return None;
        }
        let ChatItem::User(text) = self.session(session)?.items.get(at)? else {
            return None;
        };
        let text = text.clone();
        self.cancel(session);
        self.emit(session, Event::Rewound(at));
        if let Some(held) = self.held(session) {
            held.stop();
        }
        self.flush(session);
        self.resume(session);
        Some(text)
    }

    /// Replays the conversation the agent still holds when it supports
    /// `session/load`. A terminal run starts again on its agent session,
    /// unless its process is still running.
    fn resume(&mut self, session: u64) {
        let Some(state) = self.session(session) else {
            return;
        };
        if state.mode == Mode::Terminal {
            self.resume_terminal(session);
            return;
        }
        if state.closed || !self.load_history(session) {
            return;
        }
        if let Some(held) = self.sessions.get(&session)
            && held.state.record.is_none()
            && let Ok(record) = held.store().create_session()
        {
            self.emit(session, Event::Filed(record));
        }
        let Some(state) = self.session(session) else {
            return;
        };
        let launch = launch(state);
        self.start(session, launch);
        self.emit(session, Event::Connecting);
    }

    /// Dropping the agent's [`acp::Session`] is what tears its process down.
    fn close(&mut self, session: u64) {
        // Before the connection goes: an agent whose stdin closes half way
        // through answering has a request it can never finish.
        self.cancel(session);
        self.emit(session, Event::Archived);
        if let Some(held) = self.held(session) {
            held.stop();
            held.waiters.clear();
        }
        self.flush(session);
    }

    fn unarchive(&mut self, session: u64) {
        if !self.load_history(session) {
            return;
        }
        self.emit(session, Event::Unarchived);
        self.flush(session);
    }

    fn deliver(&mut self, session: u64, content: String) -> Result<(), String> {
        if self
            .session(session)
            .is_some_and(|state| state.mode == Mode::Terminal)
        {
            return Err("messages to a terminal run are typed in its terminal".to_owned());
        }
        if !self.load_history(session) {
            return Err("the session is not open in Cydonia".to_owned());
        }
        if !self.gates.sessions && !self.session(session).is_some_and(|state| state.live()) {
            let off = "sessions are off — turn them on in Settings › Features".to_owned();
            self.notice(session, true, off.clone());
            return Err(off);
        }
        if self.session(session).is_some_and(|state| state.closed) {
            self.unarchive(session);
        }
        if self
            .session(session)
            .is_some_and(|state| state.idle() && state.resumable())
        {
            self.resume(session);
        }
        self.send(session, content);
        Ok(())
    }

    fn send(&mut self, session: u64, content: String) {
        let Some(state) = self.session(session) else {
            return;
        };
        if state.closed {
            return;
        }
        self.emit(
            session,
            Event::Touched {
                at: SystemTime::now(),
                content: content.clone(),
            },
        );
        let Some(state) = self.session(session) else {
            return;
        };
        if state.mode == Mode::Terminal {
            return;
        }
        if state.streaming || !state.live() {
            self.emit(session, Event::Queued(content));
            self.flush(session);
        } else {
            self.prompt(session, content);
        }
    }

    fn settled(&mut self, session: u64) -> Option<Settled> {
        self.load_history(session);
        self.session(session)?.settled()
    }

    /// A pending permission request is answered `Cancelled` before
    /// `session/cancel` goes out, as the protocol asks.
    fn cancel(&mut self, session: u64) {
        let Some(held) = self.held(session) else {
            return;
        };
        if let Some(reply) = held.reply.take() {
            reply.send(RequestPermissionResponse::cancelled());
            self.emit(session, Event::Answered);
        }
        let failed = self
            .sessions
            .get(&session)
            .and_then(|held| held.live()?.cancel().err());
        if let Some(error) = failed {
            let text = format!("cancel failed: {}", acp::error_text(&error));
            self.notice(session, true, text);
        }
    }

    fn offered(&mut self, session: u64) -> Offers {
        self.offering(session)
    }

    fn offers(&mut self, cwd: PathBuf, agent: Agent) -> Offers {
        self.offers.get(&cwd, &agent)
    }

    /// Applied here as well as sent: the agent's `CurrentModeUpdate` is the
    /// confirmation, and settles any disagreement when it lands.
    fn set_mode(&mut self, session: u64, mode: String) -> bool {
        let offered = self
            .offered(session)
            .modes
            .is_some_and(|modes| modes.available_modes.iter().any(|offer| *offer.id == *mode));
        if !offered {
            return false;
        }
        if let Some(live) = self.sessions.get(&session).and_then(|held| held.live()) {
            live.set_mode(&mode);
        }
        self.emit(session, Event::ModeSet(mode.clone()));
        if !self.choose(session, |choices| choices.mode = Some(mode.clone())) {
            self.remember_default(session, move |cwd, entry| {
                preferences::remember_mode(cwd, entry, &mode)
            });
        }
        self.save_preferences(session);
        true
    }

    fn set_config(
        &mut self,
        session: u64,
        config: String,
        value: SessionConfigOptionValue,
    ) -> bool {
        let offered = self
            .offered(session)
            .config
            .iter()
            .any(|option| *option.id == *config && choices::supports(option, &value));
        if !offered {
            return false;
        }
        if let Some(live) = self.sessions.get(&session).and_then(|held| held.live()) {
            live.set_config_option(&config, value.clone());
        }
        self.emit(
            session,
            Event::ConfigSet {
                id: config.clone(),
                value: value.clone(),
            },
        );
        let kept = self.choose(session, |choices| {
            choices.config.insert(config.clone(), value.clone());
        });
        if !kept {
            self.remember_default(session, move |cwd, entry| {
                preferences::remember_config(cwd, entry, &config, value)
            });
        }
        self.save_preferences(session);
        true
    }

    fn notice(&mut self, session: u64, failed: bool, text: String) {
        self.emit(session, Event::Notice { failed, text });
    }

    fn respond_permission(&mut self, session: u64, option: String) {
        let Some(reply) = self.held(session).and_then(|held| held.reply.take()) else {
            return;
        };
        reply.send(RequestPermissionResponse::selected(option));
        self.emit(session, Event::Answered);
    }

    fn unqueue(&mut self, session: u64, ix: usize) -> Option<String> {
        let content = self.session(session)?.queue.get(ix)?.clone();
        self.emit(session, Event::Unqueued(ix));
        Some(content)
    }

    fn rename(&mut self, session: u64, name: Option<String>) {
        self.emit(session, Event::Renamed(name));
        self.flush(session);
    }

    /// The user's name where the user gave one, else the agent's title.
    fn retitle(&mut self, session: u64, title: String) {
        let Some(state) = self.session(session) else {
            return;
        };
        let event = match state.name {
            Some(_) => Event::Renamed(Some(title)),
            None => Event::Retitled(title),
        };
        self.emit(session, event);
        self.flush(session);
    }

    fn terminal_title(&mut self, session: u64, title: String) {
        let title = title.trim();
        let mut chars = title.chars();
        let (title, working) = match chars.next() {
            Some(mark)
                if (matches!(mark, '\u{2800}'..='\u{28ff}') || ACTIVITY_MARKS.contains(mark))
                    && chars.next().is_none_or(char::is_whitespace) =>
            {
                (title[mark.len_utf8()..].trim(), true)
            }
            _ => (title, false),
        };
        self.terminal_works(session, working);
        if title.is_empty()
            || self
                .session(session)
                .is_none_or(|state| state.mode != Mode::Terminal || state.title == title)
        {
            return;
        }
        self.emit(session, Event::Retitled(title.to_owned()));
        self.flush(session);
    }

    fn label(&mut self, session: u64, labels: Vec<String>) {
        let labels = label::normalize_all(labels);
        self.emit(session, Event::Labelled(labels));
        self.flush(session);
    }

    fn set_entry(&mut self, session: u64, entry: Agent) {
        if self
            .session(session)
            .is_some_and(|state| state.entry != entry)
        {
            self.emit(session, Event::Reentered(entry));
        }
    }

    fn terminal(&mut self, session: u64, standing: Standing) {
        self.terminal_stands(session, standing);
    }

    fn snapshot(&mut self) -> Vec<State> {
        self.sessions
            .values()
            .map(|held| held.state.clone())
            .collect()
    }
}

/// What session `record` of `store` is called by, issuing a number where it
/// holds none: among its agent identity's sessions, by the handle `identities`
/// give the identity's id, and among the project's entries where it has no
/// identity, or one no longer held.
fn numbered(
    store: &Project,
    record: &str,
    identity: Option<&str>,
    identities: &[Identity],
) -> Option<Number> {
    let handle = identity.and_then(|id| identities.iter().find(|held| held.id == id));
    match handle {
        Some(held) => store.number_agent_session(&held.handle, record).ok(),
        None => store.session_number(record, false).ok().flatten(),
    }
}

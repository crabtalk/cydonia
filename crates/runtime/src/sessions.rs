//! The sessions the runtime holds, and every change made to one.
//!
//! Each command applies its [`Event`]s to the runtime's own [`State`] and
//! puts them in the outbox, in order, for whoever shows the session. An agent
//! process runs on a [`Pump`] the host drives: it awaits the connection, then
//! hands the agent's output back through [`Runtime::connected`],
//! [`Runtime::unreachable`] and [`Runtime::ingest`].

use crate::{
    Out, Runtime,
    agent::{
        Agent,
        acp::{self, Launch},
    },
    preferences::{self, Choices, Offers},
    session::{Event, Flight, History, Prompt, State},
};
use artifact::{
    kind::Kind,
    project::{Project as _, fs::Project},
    session::{chat::ChatItem, mode::Mode, record::Record, summary::Summary},
};
use cydonia_acp::proto::{
    RequestPermissionRequest, RequestPermissionResponse, SessionConfigOptionValue, SessionUpdate,
};
use cydonia_acp_events::Reply;
use mcp::rail::Settled;
use serde::{Deserialize, Serialize};
use std::{path::PathBuf, sync::mpsc, time::SystemTime};
use tokio::task::JoinHandle;

/// What a reply to a session's wait carries.
pub type Waiter = mpsc::Sender<Result<Settled, String>>;

/// One session as the runtime holds it: its state, and what only this side
/// has — the agent process, the reply a permission request waits on, and the
/// tool calls waiting on it to settle.
pub(crate) struct Held {
    pub(crate) state: State,
    live: Option<acp::Session>,
    reply: Option<Reply<RequestPermissionResponse>>,
    waiters: Vec<Waiter>,
}

impl Held {
    fn new(state: State) -> Self {
        Self {
            state,
            live: None,
            reply: None,
            waiters: Vec::new(),
        }
    }

    /// Where it is filed: its project's store.
    fn store(&self) -> Project {
        Project::new(&self.state.cwd)
    }
}

/// An agent process being started for a session, for the host to drive: await
/// `opening`, then read `events` until they end.
pub struct Pump {
    pub opening: JoinHandle<anyhow::Result<acp::Session>>,
    pub events: acp::Events,
    /// A sender kept open until the connection is up — see
    /// [`acp::spend_replay`]. Drop it once that is done.
    pub echo: Option<acp::Sender>,
}

impl Pump {
    fn start(entry: &Agent, launch: Launch) -> Self {
        let entry = entry.clone();
        // Ours, not the launch's: a launch that fails still wrote to its
        // stderr, and a receiver the launch owned would be dropped with it.
        let (tx, events) = acp::channel();
        let echo = Some(tx.clone());
        let opening =
            acp::runtime().spawn(async move { acp::Session::spawn(&entry, launch, tx).await });
        Self {
            opening,
            events,
            echo,
        }
    }
}

impl Drop for Pump {
    /// Dropping a Tokio join handle alone detaches the startup task.
    fn drop(&mut self) {
        self.opening.abort();
    }
}

/// How a session is opened.
#[derive(Clone, Serialize, Deserialize)]
pub struct Opening {
    pub entry: Agent,
    pub cwd: PathBuf,
    pub mode: Mode,
    /// The choices the launch starts from.
    pub preferences: Choices,
    /// Its first prompt, sent as soon as the agent is up.
    pub seed: Option<String>,
    pub identity: Option<String>,
    pub article: Option<String>,
}

impl Runtime {
    fn held(&mut self, id: u64) -> Option<&mut Held> {
        self.sessions.get_mut(&id)
    }

    /// A session's state, as the runtime holds it.
    pub fn session(&self, id: u64) -> Option<&State> {
        self.sessions.get(&id).map(|held| &held.state)
    }

    /// Session `id` as it stands, for a window about to show it. Its events
    /// still in the outbox are taken out: the state already carries them.
    pub fn snapshot(&mut self, id: u64) -> Option<State> {
        self.outbox
            .retain(|out| !matches!(out, Out::Event(of, _) if *of == id));
        self.session(id).cloned()
    }

    fn mint(&mut self) -> u64 {
        let id = self.next;
        self.next += 1;
        id
    }

    fn emit(&mut self, id: u64, event: Event) {
        let Some(held) = self.sessions.get_mut(&id) else {
            return;
        };
        held.state.apply(&event);
        self.outbox.push(Out::Event(id, event));
    }

    /// Open a session. One shown in the transcript is filed and gets an agent
    /// at once; a terminal run is the window's to start.
    pub fn open(&mut self, opening: Opening) -> u64 {
        let id = self.mint();
        let mut state = State::new(
            id,
            opening.entry,
            opening.cwd,
            opening.mode,
            opening.preferences,
        );
        state.identity = opening.identity;
        state.article = opening.article;
        state.queue.extend(opening.seed);
        if state.mode == Mode::Gui {
            state.record = Project::new(&state.cwd).create_session().ok();
            let launch = Launch {
                choices: state.preferences.clone(),
                record: state.record.clone(),
                ..Launch::new(state.cwd.clone())
            };
            self.outbox
                .push(Out::Pump(id, Pump::start(&state.entry, launch)));
            state.connection = crate::session::Connection::Connecting;
        }
        self.sessions.insert(id, Held::new(state));
        id
    }

    /// Hold a filed session, idle: a launch must not spawn an agent per
    /// session. The transcript is read now when `record` is given, and left on
    /// disk for [`Self::load_history`] otherwise.
    pub fn restore(
        &mut self,
        cwd: PathBuf,
        entry: Agent,
        stored: Result<Record, Summary>,
        identity: Option<(&str, &Choices)>,
    ) -> u64 {
        let id = self.mint();
        let record = match &stored {
            Ok(record) => record.id.clone(),
            Err(summary) => summary.id.clone(),
        };
        let preferences = preferences::load(&cwd, &entry, Some(&record));
        let mut state = match stored {
            Ok(record) => State::restore(id, cwd, entry, record, preferences),
            Err(summary) => State::restore_unloaded(id, cwd, entry, summary, preferences),
        };
        if let Some((identity, choices)) = identity {
            state.identity = Some(identity.to_owned());
            state.preferences = choices.clone();
        }
        self.sessions.insert(id, Held::new(state));
        id
    }

    /// A new session holding `source`'s turns before `before`.
    pub fn fork(&mut self, source: u64, before: usize) -> Option<u64> {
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
        let id = self.mint();
        let mut state = State::restore(id, cwd, entry, record, choices);
        state.record = None;
        state.written = false;
        self.sessions.insert(id, Held::new(state));
        self.flush(id);
        Some(id)
    }

    /// Let a session go, and its agent with it.
    pub fn remove(&mut self, id: u64) {
        if self.sessions.remove(&id).is_some() {
            self.outbox.push(Out::Stop(id));
        }
    }

    /// Run session `id` as `identity`, with its choices.
    pub fn adopt(&mut self, id: u64, identity: String, preferences: Choices) {
        self.emit(
            id,
            Event::Adopted {
                identity,
                preferences,
            },
        );
    }

    /// Read the transcript back off disk, where it was left unloaded. `false`
    /// for no such session, or turns that would not read.
    pub fn load_history(&mut self, id: u64) -> bool {
        let Some(held) = self.sessions.get(&id) else {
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
        self.emit(id, Event::HistoryLoaded(Box::new(history)));
        true
    }

    /// Leave an archived session's transcript on disk, where what is on disk
    /// is what it holds. `saving` is a draft write still on its way, which
    /// keeps it.
    pub fn unload_history(&mut self, id: u64, saving: bool) {
        let Some(held) = self.sessions.get(&id) else {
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
        self.emit(id, Event::HistoryUnloaded { preview });
    }

    /// The id this session is filed under, minted now if it has none. The
    /// session is on disk under it before this returns: the tools find a
    /// session by its file.
    pub fn mint_record(&mut self, id: u64) -> Option<String> {
        let held = self.sessions.get(&id)?;
        if held.state.mode == Mode::Terminal {
            return None;
        }
        if held.state.record.is_none()
            && let Ok(record) = held.store().create_session()
        {
            self.emit(id, Event::Filed(record));
        }
        let held = self.sessions.get(&id)?;
        if held.state.record.is_some() && !held.state.written {
            self.write(id);
        }
        let held = self.sessions.get(&id)?;
        if held.state.number.is_none()
            && let Some(number) = held
                .state
                .record
                .as_deref()
                .and_then(|record| held.store().number(Kind::Session, record).ok())
        {
            self.emit(id, Event::Numbered(number));
        }
        self.session(id)?.record.clone()
    }

    /// Give a session the file that keeps, even before its first prompt.
    pub fn retain(&mut self, id: u64) -> Option<String> {
        if !self.load_history(id) {
            return None;
        }
        self.mint_record(id)?;
        self.write(id);
        self.session(id)?.record.clone()
    }

    /// Save a conversation after its first prompt or fork.
    pub fn flush(&mut self, id: u64) {
        if self
            .session(id)
            .is_none_or(|state| state.mode == Mode::Terminal)
            || !self.load_history(id)
        {
            return;
        }
        let Some(state) = self.session(id) else {
            return;
        };
        if state.unsaid() && state.fork.is_none() {
            return;
        }
        self.mint_record(id);
        if self.session(id).is_some_and(|state| state.record.is_some()) {
            self.write(id);
        }
    }

    /// Write the transcript under the session's record, and its choices
    /// beside it. The history must be loaded.
    fn write(&mut self, id: u64) {
        let Some(held) = self.sessions.get(&id) else {
            return;
        };
        if held.state.mode == Mode::Terminal {
            return;
        }
        let saved = held.store().save_session(&held.state.to_record()).is_ok();
        if saved && !held.state.written {
            self.emit(id, Event::Written);
        }
        self.save_preferences(id);
    }

    fn save_preferences(&mut self, id: u64) {
        let Some(state) = self.session(id) else {
            return;
        };
        if state.identity.is_none()
            && let Some(record) = &state.record
            && let Err(error) =
                preferences::remember_session(&state.cwd, &state.entry, record, &state.preferences)
        {
            self.notice(
                id,
                true,
                &format!("Could not save session choices: {error}"),
            );
        }
    }

    /// Take what is typed in the session's message field.
    pub fn set_draft(&mut self, id: u64, draft: String) {
        if self.session(id).is_some_and(|state| state.draft != draft) {
            self.emit(id, Event::Drafted(draft));
        }
    }

    /// Keep the draft. A session whose record is written hands back the write
    /// of the draft alone, to run off the caller's thread; any other is
    /// flushed here.
    pub fn save_draft(&mut self, id: u64) -> Option<impl FnOnce() + Send + use<>> {
        let held = self.sessions.get(&id)?;
        if held.state.mode == Mode::Terminal {
            return None;
        }
        match (&held.state.record, held.state.written) {
            (Some(record), true) => {
                let (store, record, draft) =
                    (held.store(), record.clone(), held.state.draft.clone());
                Some(move || {
                    let _ = store.save_draft(&record, &draft);
                })
            }
            _ => {
                self.flush(id);
                None
            }
        }
    }

    /// Cut the transcript back to before the user message at `at` and return
    /// that message. The agent is restarted on a fresh session, and what is
    /// left goes to it as history with the next prompt.
    pub fn rewind(&mut self, id: u64, at: usize) -> Option<String> {
        if !self.load_history(id) {
            return None;
        }
        let ChatItem::User(text) = self.session(id)?.items.get(at)? else {
            return None;
        };
        let text = text.clone();
        self.cancel(id);
        self.emit(id, Event::Rewound(at));
        if let Some(held) = self.held(id) {
            held.live = None;
        }
        self.outbox.push(Out::Stop(id));
        self.flush(id);
        self.resume(id);
        Some(text)
    }

    /// Point the session at an agent again, replaying the conversation the
    /// agent still holds when it supports `session/load`.
    pub fn resume(&mut self, id: u64) {
        let Some(state) = self.session(id) else {
            return;
        };
        if state.mode == Mode::Terminal || state.closed || !self.load_history(id) {
            return;
        }
        if let Some(held) = self.sessions.get(&id)
            && held.state.record.is_none()
            && let Ok(record) = held.store().create_session()
        {
            self.emit(id, Event::Filed(record));
        }
        let Some(state) = self.session(id) else {
            return;
        };
        let launch = Launch {
            previous: state.agent_session.clone(),
            history: (state.fork.is_some() || state.replay.is_some()).then(|| {
                let end = state.replay.unwrap_or(usize::MAX).min(state.items.len());
                acp::history(&state.items[..end])
            }),
            history_pending: state.replay.is_some(),
            choices: state.preferences.clone(),
            record: state.record.clone(),
            ..Launch::new(state.cwd.clone())
        };
        let pump = Pump::start(&state.entry, launch);
        self.outbox.push(Out::Pump(id, pump));
        self.emit(id, Event::Connecting);
    }

    /// Close the connection and keep the transcript. Dropping the agent's
    /// [`acp::Session`] is what tears its process down.
    pub fn close(&mut self, id: u64) {
        // Before the connection goes: an agent whose stdin closes half way
        // through answering has a request it can never finish.
        self.cancel(id);
        self.emit(id, Event::Archived);
        if let Some(held) = self.held(id) {
            held.live = None;
            held.waiters.clear();
        }
        self.outbox.push(Out::Stop(id));
        self.flush(id);
    }

    /// Bring an archived session back into use.
    pub fn unarchive(&mut self, id: u64) {
        if !self.load_history(id) {
            return;
        }
        self.emit(id, Event::Unarchived);
        self.flush(id);
    }

    /// Send now, or queue it for whenever there is an agent to send it to —
    /// a turn in flight, or a connection still being made.
    pub fn send(&mut self, id: u64, content: String) {
        let Some(state) = self.session(id) else {
            return;
        };
        if state.closed {
            return;
        }
        self.emit(id, Event::Touched(SystemTime::now()));
        let Some(state) = self.session(id) else {
            return;
        };
        if state.mode == Mode::Terminal {
            return;
        }
        if state.streaming || !state.live() {
            self.emit(id, Event::Queued(content));
            self.flush(id);
        } else {
            self.prompt(id, content);
        }
    }

    /// Answer `reply` when this session settles: at once if it already has.
    pub fn wait(&mut self, id: u64, reply: Waiter) {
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

    fn prompt(&mut self, id: u64, content: String) {
        self.mint_record(id);
        let Some(held) = self.sessions.get(&id) else {
            return;
        };
        let Some(live) = &held.live else {
            self.emit(id, Event::Requeued(content));
            return;
        };
        let article = held
            .state
            .article
            .as_deref()
            .and_then(|article| held.store().number(Kind::Article, article).ok());
        live.prompt(&content, held.state.number, article);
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

    /// Cancel the in-flight turn. A pending permission request is answered
    /// `Cancelled` before `session/cancel` goes out, as the protocol asks.
    pub fn cancel(&mut self, id: u64) {
        let Some(held) = self.held(id) else {
            return;
        };
        if let Some(reply) = held.reply.take() {
            reply.send(RequestPermissionResponse::cancelled());
            self.emit(id, Event::Answered);
        }
        let failed = self
            .sessions
            .get(&id)
            .and_then(|held| held.live.as_ref()?.cancel().err());
        if let Some(error) = failed {
            let text = format!("cancel failed: {}", acp::error_text(&error));
            self.notice(id, true, &text);
        }
    }

    /// What the agent offers this session, and what it is on: the live
    /// connection's while there is one, otherwise the last it offered with
    /// this session's choices on.
    pub fn offered(&self, id: u64) -> Offers {
        let Some(state) = self.session(id) else {
            return Offers::default();
        };
        match state.live() {
            true => Offers {
                modes: state.modes.clone(),
                config: state.config.clone(),
            },
            false => self
                .offers
                .get(&state.cwd, &state.entry)
                .with(&state.preferences),
        }
    }

    /// Switch the agent's mode (`session/set_mode`), applied here as well as
    /// sent: the agent's `CurrentModeUpdate` is the confirmation, and settles
    /// any disagreement when it lands. Answers whether the agent offers it.
    pub fn set_mode(&mut self, id: u64, mode: &str) -> bool {
        let offered = self
            .offered(id)
            .modes
            .is_some_and(|modes| modes.available_modes.iter().any(|offer| &*offer.id == mode));
        if !offered {
            return false;
        }
        if let Some(live) = self.sessions.get(&id).and_then(|held| held.live.as_ref()) {
            live.set_mode(mode);
        }
        self.emit(id, Event::ModeSet(mode.to_owned()));
        self.save_preferences(id);
        true
    }

    /// The same for a config option, which is where the model lives
    /// (`session/set_config_option`).
    pub fn set_config(&mut self, id: u64, config: &str, value: SessionConfigOptionValue) -> bool {
        let offered = self
            .offered(id)
            .config
            .iter()
            .any(|option| &*option.id == config && preferences::supports(option, &value));
        if !offered {
            return false;
        }
        if let Some(live) = self.sessions.get(&id).and_then(|held| held.live.as_ref()) {
            live.set_config_option(config, value.clone());
        }
        self.emit(
            id,
            Event::ConfigSet {
                id: config.to_owned(),
                value,
            },
        );
        self.save_preferences(id);
        true
    }

    /// Say something in the session's transcript.
    pub fn notice(&mut self, id: u64, failed: bool, text: &str) {
        self.emit(
            id,
            Event::Notice {
                failed,
                text: text.to_owned(),
            },
        );
    }

    /// Answer the pending permission request with the chosen option id.
    pub fn respond_permission(&mut self, id: u64, option: String) {
        let Some(reply) = self.held(id).and_then(|held| held.reply.take()) else {
            return;
        };
        reply.send(RequestPermissionResponse::selected(option));
        self.emit(id, Event::Answered);
    }

    /// Take back the `ix`th waiting prompt, and answer it.
    pub fn unqueue(&mut self, id: u64, ix: usize) -> Option<String> {
        let content = self.session(id)?.queue.get(ix)?.clone();
        self.emit(id, Event::Unqueued(ix));
        Some(content)
    }

    /// Give the session your name for it, or take it off.
    pub fn rename(&mut self, id: u64, name: Option<String>) {
        self.emit(id, Event::Renamed(name));
        self.flush(id);
    }

    /// An agent's rename of its own session: the user's name where the user
    /// gave one, else the agent's title.
    pub fn retitle(&mut self, id: u64, title: String) {
        let Some(state) = self.session(id) else {
            return;
        };
        let event = match state.name {
            Some(_) => Event::Renamed(Some(title)),
            None => Event::Retitled(title),
        };
        self.emit(id, event);
        self.flush(id);
    }

    /// Put `labels` on the session, normalised.
    pub fn label(&mut self, id: u64, labels: Vec<String>) {
        self.emit(id, Event::Labelled(labels));
        self.flush(id);
    }

    /// Point the session at `entry`, the program it runs now.
    pub fn set_entry(&mut self, id: u64, entry: Agent) {
        if self.session(id).is_some_and(|state| state.entry != entry) {
            self.emit(id, Event::Reentered(entry));
        }
    }

    /// Whether a terminal run's process failed.
    pub fn terminal(&mut self, id: u64, failed: bool) {
        let event = match failed {
            true => Event::Unreachable,
            false => Event::Idle,
        };
        self.emit(id, event);
    }

    /// The agent never answered: what it said on its stderr first, then why.
    pub fn unreachable(&mut self, id: u64, said: Vec<String>, error: String) {
        self.emit(id, Event::Unreachable);
        for line in said {
            self.emit(id, Event::Stderr(line));
        }
        self.notice(id, true, &format!("connection failed: {error}"));
        self.settle(id);
    }

    /// The agent answered and its session is open.
    pub fn connected(&mut self, id: u64, session: acp::Session) {
        let Some(held) = self.held(id) else {
            return;
        };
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
                if preferences::supports(option, value) && preferences::current(option) != *value {
                    session.set_config_option(&option.id, value.clone());
                    preferences::adopt(option, value.clone());
                }
            }
            let agent_session = session.session_id.to_string();
            held.live = Some(session);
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
                self.notice(id, true, &format!("Could not save agent options: {error}"));
            }
        }
        // Whatever was typed while it had no agent goes now, and the agent's
        // own id is written down for a later launch to load.
        self.drain(id);
        self.flush(id);
    }

    /// What the agent said, in the order it said it. Answers whether a turn is
    /// still in flight.
    pub fn ingest(&mut self, id: u64, events: Vec<acp::Event>) -> bool {
        for event in events {
            if self.session(id).is_none_or(|state| state.closed) {
                break;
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
                        held.live = None;
                    }
                    self.emit(id, Event::Lost);
                    self.flush(id);
                    self.settle(id);
                }
            }
        }
        self.session(id).is_some_and(|state| state.streaming)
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
            .map(|option| crate::session::Choice {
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

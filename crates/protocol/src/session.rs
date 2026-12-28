//! A session's state, the events that change it, and the one function that
//! applies them.
//!
//! The runtime applies each event to its own [`State`] and then hands it to the
//! window, which applies it to its copy with the same [`State::apply`]. The
//! two copies agree as long as the window applies every event the runtime
//! sent, in the order it sent them, and nothing else: [`State::apply`] reads
//! nothing but the state and the event.

use crate::{
    agent::Agent,
    choices::{self, Choices, Offers},
};
use artifact::session::{
    chat::{self, AppCall, ChatItem, PlanStatus, ToolStatus},
    mode::Mode,
    number::Number,
    record::{ForkOrigin, Record},
    summary::Summary,
};
use cydonia_acp_proto::{
    ContentBlock, MaybeUndefined, PermissionOptionKind, PlanEntryStatus, SessionConfigOption,
    SessionConfigOptionValue, SessionModeState, SessionUpdate, StopReason, ToolCallContent,
    ToolCallStatus,
};
use serde::{Deserialize, Serialize};
use std::{
    borrow::Cow,
    collections::{BTreeMap, VecDeque},
    path::PathBuf,
    time::{Duration, SystemTime, UNIX_EPOCH},
};

/// How much of an agent's stderr one block keeps. An agent that logs a line a
/// second all afternoon must not be what grows the transcript without end, and
/// the tail is the half worth keeping: what a process said last is what it
/// said about dying.
const STDERR_KEEP: usize = 16 * 1024;

/// The turn a session settled on.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Settled {
    /// Counted from 1, as `session_read` counts. 0 when nothing was said.
    pub turn: u64,
    /// The agent's last message in that turn.
    pub answer: Option<String>,
    /// The last notice in that turn: why it stopped short, where it did.
    pub notice: Option<String>,
}

/// A session started for an agent.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Started {
    /// Its [`State::navigation_key`].
    pub id: String,
    /// What it is called by. Terminal runs have none.
    pub number: Option<Number>,
    /// The message went to the agent's current session rather than a new one.
    #[serde(default)]
    pub resumed: bool,
}

/// How much of the context window the conversation has taken, as the agent
/// counts it. Not written to the record: whichever agent reads the transcript
/// back counts for itself.
#[derive(Clone, Copy, Debug, Serialize, Deserialize)]
pub struct Usage {
    pub used: u64,
    pub size: u64,
}

impl Usage {
    /// How full, as a fraction. A window of no size is an agent that does not
    /// count, and there is nothing to draw for it.
    pub fn fraction(&self) -> Option<f32> {
        (self.size > 0).then(|| (self.used as f32 / self.size as f32).clamp(0., 1.))
    }
}

/// The turn in flight: when it started, and what the context had spent by then.
#[derive(Clone, Copy, Debug, Serialize, Deserialize)]
pub struct Flight {
    pub at: SystemTime,
    pub used: u64,
}

/// One way to answer a permission request. `kind` is what decides how the
/// button paints — allow and reject must not look alike.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Choice {
    pub id: String,
    pub name: String,
    pub kind: PermissionOptionKind,
}

/// A permission request the agent is waiting on.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Prompt {
    /// The tool call the agent asks about.
    pub call: String,
    pub title: String,
    pub options: Vec<Choice>,
}

/// A slash command the agent offers for this session — what to type, and what
/// it does.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Command {
    pub name: String,
    pub description: String,
}

/// Whether the session can talk to an agent right now.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Connection {
    /// No agent process: read back from disk, archived, or given up on.
    Idle,
    Connecting,
    Live,
    /// The agent went away on its own — a crash, or a closed stdout.
    Lost,
}

/// A transcript read back off disk.
#[derive(Clone, Serialize, Deserialize)]
pub struct History {
    pub items: Vec<ChatItem>,
    pub sent_at: BTreeMap<usize, u64>,
    pub fork: Option<ForkOrigin>,
    pub replay: Option<usize>,
    pub draft: String,
}

/// What a session holds, on the runtime and in the window alike.
#[derive(Clone, Serialize, Deserialize)]
pub struct State {
    pub id: u64,
    /// What it is called by, `#43` or `@claude#3`, once it has a file.
    pub number: Option<Number>,
    /// The numbers it had before its agent's handle changed, which still name
    /// it.
    pub former: Vec<Number>,
    /// The program it runs.
    pub entry: Agent,
    /// The directory the agent runs in, which is its project's.
    pub cwd: PathBuf,
    pub connection: Connection,
    pub mode: Mode,
    pub items: Vec<ChatItem>,
    /// The items before this index are as the session's file holds them. Its
    /// holder moves it past those it saves.
    #[serde(skip)]
    pub changed_from: usize,
    /// Whether the transcript is left on disk — see [`Event::HistoryLoaded`].
    pub history_unloaded: bool,
    /// [`State::preview`] as it stood when the history was unloaded.
    pub unloaded_preview: String,
    pub fork: Option<ForkOrigin>,
    /// See [`Record::replay`].
    pub replay: Option<usize>,
    pub draft: String,
    /// When each user message was sent, in Unix seconds, by its index in the
    /// transcript. Held while the history is unloaded too.
    pub sent_at: BTreeMap<usize, u64>,
    pub plan: Vec<(String, PlanStatus)>,
    pub permission: Option<Prompt>,
    pub commands: Vec<Command>,
    /// The modes the agent offers and the one it is in. Belongs to the agent
    /// process rather than to the transcript: filled when a connection goes
    /// live, left where it is when one goes away.
    pub modes: Option<SessionModeState>,
    /// The same for config options, which is where the model lives.
    pub config: Vec<SessionConfigOption>,
    /// What the session's next launch asks the agent for.
    pub preferences: Choices,
    /// The agent identity it runs as, by id — see [`Record::identity`]. While
    /// it is set, no choices are kept for the session alone.
    pub identity: Option<String>,
    pub usage: Option<Usage>,
    pub flight: Option<Flight>,
    /// The agent's own name for the session.
    pub title: String,
    /// The name you typed, which the agent never overwrites.
    pub name: Option<String>,
    /// Last user submission, or creation time before the first message.
    pub updated: SystemTime,
    /// The agent's own id for this session — what `session/load` resumes.
    pub agent_session: Option<String>,
    /// The id this session is filed under.
    pub record: Option<String>,
    /// Whether [`Self::record`] has a file behind it.
    pub written: bool,
    /// Whether it is archived. Sending to it clears this.
    pub closed: bool,
    /// Its labels, normalised — see [`artifact::label`].
    pub labels: Vec<String>,
    pub streaming: bool,
    /// Prompts waiting for an agent to send them to.
    pub queue: VecDeque<String>,
}

/// How a terminal run's process stands, as the window running it says.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Standing {
    Running,
    /// It ended by itself, without failing.
    Exited,
    /// It did not start, ended with an error, or lost its connection.
    Failed,
}

/// A change to a session, as the runtime made it.
#[derive(Clone, Serialize, Deserialize)]
pub enum Event {
    /// An agent is being started for it.
    Connecting,
    /// The agent answered and the session is open on it.
    Connected {
        agent_session: String,
        modes: Option<SessionModeState>,
        config: Vec<SessionConfigOption>,
    },
    /// A terminal run is on the agent's own session of this id.
    Attached(String),
    /// The connection did not open, or a terminal run failed.
    Unreachable,
    /// A terminal run's process is running in a window.
    Running,
    /// The window a terminal run was running in is gone.
    Idle,
    Update(Box<SessionUpdate>),
    /// The agent asks to run a tool call. Replaces any request before it.
    Asked(Prompt),
    /// The request was answered.
    Answered,
    /// A tool call the agent made finished, and has a page to show it.
    AppCalled(Box<AppCall>),
    /// One line the agent wrote to its stderr.
    Stderr(String),
    /// The turn settled: its stop reason, or the agent's error.
    TurnEnded(Result<StopReason, String>),
    /// The agent's connection closed under it.
    Lost,
    Notice {
        failed: bool,
        text: String,
    },
    /// A prompt went to the agent.
    Prompted {
        content: String,
        at: u64,
        flight: Flight,
    },
    /// The user sent `content`, at `at`.
    Touched {
        at: SystemTime,
        content: String,
    },
    Queued(String),
    /// A prompt taken off the queue that found no agent, put back in front.
    Requeued(String),
    /// The front of the queue was taken to be sent.
    Dequeued,
    Unqueued(usize),
    ModeSet(String),
    ConfigSet {
        id: String,
        value: SessionConfigOptionValue,
    },
    /// The choices the next launch asks for, recaptured from what the agent
    /// is on.
    Chose(Choices),
    Filed(String),
    Numbered(Number),
    Written,
    Rewound(usize),
    Archived,
    Unarchived,
    Renamed(Option<String>),
    Retitled(String),
    Labelled(Vec<String>),
    Drafted(String),
    Adopted {
        identity: String,
        preferences: Choices,
    },
    /// The program it runs, as the machine's agents name it now.
    Reentered(Agent),
    HistoryLoaded(Box<History>),
    HistoryUnloaded {
        preview: String,
    },
    /// The runtime holds the session from now on, as it stands.
    Held(Box<State>),
    /// The runtime holds the session no longer.
    Released,
}

/// A change to the session with this id.
#[derive(Clone, Serialize, Deserialize)]
pub struct Change {
    pub session: u64,
    pub event: Event,
}

/// How a session is opened.
#[derive(Clone, Serialize, Deserialize)]
pub struct Opening {
    pub entry: Agent,
    pub cwd: PathBuf,
    pub mode: Mode,
    /// The choices the launch starts from; where `None`, the ones the
    /// machine keeps for the agent in `cwd`.
    pub preferences: Option<Choices>,
    /// Its first prompt, sent as soon as the agent is up.
    pub seed: Option<String>,
    pub identity: Option<String>,
}

impl State {
    /// A session not yet connected: nothing said, the choices it starts from
    /// given.
    pub fn new(id: u64, entry: Agent, cwd: PathBuf, mode: Mode, preferences: Choices) -> Self {
        Self {
            id,
            number: None,
            former: Vec::new(),
            entry,
            cwd,
            connection: Connection::Idle,
            mode,
            items: Vec::new(),
            changed_from: 0,
            history_unloaded: false,
            unloaded_preview: String::new(),
            fork: None,
            replay: None,
            draft: String::new(),
            sent_at: BTreeMap::new(),
            plan: Vec::new(),
            permission: None,
            commands: Vec::new(),
            modes: None,
            config: Vec::new(),
            preferences,
            identity: None,
            usage: None,
            flight: None,
            title: String::new(),
            name: None,
            updated: SystemTime::now(),
            agent_session: None,
            record: None,
            written: false,
            closed: false,
            labels: Vec::new(),
            streaming: false,
            queue: VecDeque::new(),
        }
    }

    /// A session read back from disk.
    pub fn restore(
        id: u64,
        cwd: PathBuf,
        entry: Agent,
        record: Record,
        preferences: Choices,
    ) -> Self {
        let updated = record.at();
        Self {
            mode: record.mode,
            replay: record.replay,
            changed_from: record.items.len(),
            items: record.items,
            fork: record.fork,
            draft: record.draft,
            sent_at: record.sent_at,
            identity: record.identity,
            title: record.title,
            name: record.name,
            updated,
            agent_session: record.session,
            record: Some(record.id),
            written: true,
            number: record.number,
            closed: record.closed,
            labels: record.labels,
            ..Self::new(id, entry, cwd, Mode::Gui, preferences)
        }
    }

    /// A session read back without its transcript.
    pub fn restore_unloaded(
        id: u64,
        cwd: PathBuf,
        entry: Agent,
        summary: Summary,
        preferences: Choices,
    ) -> Self {
        let (preview, sent_at) = (summary.preview.clone(), summary.sent_at.clone());
        let mut state = Self::restore(id, cwd, entry, summary.into(), preferences);
        state.unloaded_preview = preview;
        state.sent_at = sent_at;
        state.history_unloaded = true;
        state
    }

    /// The session as its file holds it. The history must be loaded.
    pub fn to_record(&self) -> Record {
        self.to_record_from(0)
    }

    /// [`Self::to_record`] holding only the items from `from` on.
    pub fn to_record_from(&self, from: usize) -> Record {
        Record {
            number: self.number.clone(),
            id: self.record.clone().unwrap_or_default(),
            agent: self.entry.name.clone(),
            agent_id: self.entry.id.clone(),
            identity: self.identity.clone(),
            mode: self.mode,
            session: self.agent_session.clone(),
            title: self.title.clone(),
            name: self.name.clone(),
            updated: self
                .updated
                .duration_since(UNIX_EPOCH)
                .unwrap_or_default()
                .as_secs(),
            closed: self.closed,
            labels: self.labels.clone(),
            items: self.items[from..].to_vec(),
            fork: self.fork.clone(),
            replay: self.replay,
            draft: self.draft.clone(),
            sent_at: self.sent_at.clone(),
        }
    }

    /// The link to turns `from..=to` of this session, from 1:
    /// `cydonia://<project>#43:5-7`, `cydonia://<project>@claude#3:5-7`.
    /// Nothing for a session without a number yet.
    pub fn turn_link(&self, from: usize, to: usize) -> Option<String> {
        use artifact::reference::{self, Span};
        let number = self.number.as_ref()?;
        let name = reference::project_name(&self.cwd)?;
        let turns = Span {
            from: from.min(to) as u64,
            to: from.max(to) as u64,
        };
        Some(number.reference(Some(&name), Some(turns)).link())
    }

    /// The link to this session: `cydonia://<project>#43`,
    /// `cydonia://<project>@claude#3`. Nothing without a number yet.
    pub fn link(&self) -> Option<String> {
        let name = artifact::reference::project_name(&self.cwd)?;
        Some(self.number.as_ref()?.reference(Some(&name), None).link())
    }

    /// Whether the transcript is in memory, rather than left on disk.
    pub fn history_loaded(&self) -> bool {
        !self.history_unloaded
    }

    /// The start of the agent's last response as plain text — see
    /// [`artifact::text::preview`]. Empty before the agent has said anything.
    pub fn preview(&self) -> String {
        if self.history_unloaded {
            return self.unloaded_preview.clone();
        }
        chat::preview(&self.items)
    }

    /// Last user submission in milliseconds, used for sidebar ordering.
    pub fn touched(&self) -> u128 {
        self.updated
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_millis()
    }

    /// The latest session of the agent identity `identity` among `held`: its
    /// unarchived session with the latest submission, terminal runs included.
    pub fn latest<'a>(
        held: impl IntoIterator<Item = &'a Self>,
        identity: &str,
    ) -> Option<&'a Self> {
        held.into_iter()
            .filter(|state| state.identity.as_deref() == Some(identity) && !state.closed)
            .max_by_key(|state| state.touched())
    }

    /// The current session of the agent identity `identity` among `held`, the
    /// one a message to it lands in: its [`Self::latest`] that is not a
    /// terminal run.
    pub fn current<'a>(
        held: impl IntoIterator<Item = &'a Self>,
        identity: &str,
    ) -> Option<&'a Self> {
        Self::latest(
            held.into_iter()
                .filter(|state| state.mode != Mode::Terminal),
            identity,
        )
    }

    pub fn navigation_key(&self) -> Option<Cow<'_, str>> {
        self.record.as_deref().map(Cow::Borrowed).or_else(|| {
            (self.mode == Mode::Terminal).then(|| Cow::Owned(format!("terminal-{}", self.id)))
        })
    }

    /// The id this session is filed under, once there is a file under it.
    pub fn filed(&self) -> Option<&str> {
        self.record.as_deref().filter(|_| self.written)
    }

    /// Whether nothing has been said in it yet — see [`chat::nothing_said`].
    pub fn unsaid(&self) -> bool {
        self.mode == Mode::Gui && !self.history_unloaded && chat::nothing_said(&self.items)
    }

    /// How long the turn in flight has been running.
    pub fn elapsed(&self) -> Option<Duration> {
        self.flight?.at.elapsed().ok()
    }

    /// What the turn in flight has spent, as the agent counts context: the
    /// difference from what the conversation had taken when it started.
    /// `None` until an agent has counted at all.
    pub fn spent(&self) -> Option<u64> {
        Some(self.usage?.used.saturating_sub(self.flight?.used))
    }

    pub fn live(&self) -> bool {
        self.connection == Connection::Live
    }

    /// What the agent offers the session and what it is on: what it says
    /// while live, else `stored`, what it last offered in the project, with
    /// the session's choices on.
    pub fn offering(&self, stored: &Offers) -> Offers {
        match self.live() && self.mode == Mode::Gui {
            true => Offers {
                modes: self.modes.clone(),
                config: self.config.clone(),
            },
            false => stored.with(&self.preferences),
        }
    }

    /// Whether sending to it would start an agent: it is not talking to one,
    /// and one is not already on the way.
    pub fn idle(&self) -> bool {
        matches!(self.connection, Connection::Idle | Connection::Lost)
    }

    /// A session whose agent is no longer in `settings.toml` reads back but
    /// cannot reconnect — there is no command left to spawn.
    pub fn resumable(&self) -> bool {
        self.mode == Mode::Gui && !self.entry.command.is_empty()
    }

    /// What to call this session: your name, else the agent's, else the
    /// agent's own name.
    pub fn label(&self) -> String {
        match (&self.name, self.title.is_empty()) {
            (Some(name), _) => name.clone(),
            (None, false) => self.title.clone(),
            (None, true) => self.entry.name.clone(),
        }
    }

    /// The turn this session ended on, once nothing is in flight or queued, or
    /// its agent is lost. Nothing while it is still working.
    pub fn settled(&self) -> Option<Settled> {
        let lost = self.connection == Connection::Lost;
        if !lost && (self.streaming || !self.queue.is_empty()) {
            return None;
        }
        let turns = chat::turns(&self.items);
        let items = turns
            .last()
            .map_or(&[][..], |last| &self.items[last.clone()]);
        Some(Settled {
            turn: turns.len() as u64,
            answer: items.iter().rev().find_map(|item| match item {
                ChatItem::Agent(text) if !text.trim().is_empty() => Some(text.clone()),
                _ => None,
            }),
            notice: items.iter().rev().find_map(|item| match item {
                ChatItem::Notice { text, .. } => Some(text.clone()),
                _ => None,
            }),
        })
    }

    /// Apply one change. Reads nothing but `self` and `event`.
    pub fn apply(&mut self, event: &Event) {
        // Any event may add items, or go on with the last one.
        self.changes(self.items.len().saturating_sub(1));
        match event {
            Event::Connecting => {
                self.connection = Connection::Connecting;
                self.closed = false;
            }
            Event::Connected {
                agent_session,
                modes,
                config,
            } => {
                self.agent_session = Some(agent_session.clone());
                self.modes = modes.clone();
                self.config = config.clone();
                self.connection = Connection::Live;
            }
            Event::Attached(agent_session) => self.agent_session = Some(agent_session.clone()),
            Event::Unreachable => self.connection = Connection::Lost,
            Event::Running => self.connection = Connection::Live,
            Event::Idle => self.connection = Connection::Idle,
            Event::Update(update) => self.apply_update(update),
            Event::Asked(prompt) => self.permission = Some(prompt.clone()),
            Event::Answered => self.permission = None,
            Event::AppCalled(call) => {
                self.finish_thinking();
                self.items.push(ChatItem::App(call.clone()));
            }
            Event::Stderr(line) => self.stderr(line),
            Event::TurnEnded(result) => {
                if result.is_ok() {
                    self.replay = None;
                }
                self.finish_thinking();
                self.streaming = false;
                match result {
                    Ok(StopReason::EndTurn) => {}
                    Ok(StopReason::Cancelled) => {
                        self.fail_running_tools();
                        self.notice(false, "cancelled");
                    }
                    Ok(StopReason::Refusal) => self.notice(false, "the agent refused to continue"),
                    Ok(StopReason::MaxTokens) => self.notice(false, "stopped: max tokens"),
                    Ok(StopReason::MaxTurnRequests) => {
                        self.notice(false, "stopped: max turn requests")
                    }
                    Ok(other) => self.notice(false, &format!("stopped: {other:?}")),
                    Err(error) => {
                        self.fail_running_tools();
                        self.notice(true, &format!("turn failed: {error}"));
                    }
                }
            }
            Event::Lost => {
                self.connection = Connection::Lost;
                self.streaming = false;
                self.fail_running_tools();
                self.notice(true, "agent connection lost");
            }
            Event::Notice { failed, text } => self.notice(*failed, text),
            Event::Prompted {
                content,
                at,
                flight,
            } => {
                self.flight = Some(*flight);
                self.sent_at.insert(self.items.len(), *at);
                self.items.push(ChatItem::User(content.clone()));
                self.streaming = true;
            }
            Event::Touched { at, .. } => self.updated = *at,
            Event::Queued(content) => self.queue.push_back(content.clone()),
            Event::Requeued(content) => self.queue.push_front(content.clone()),
            Event::Dequeued => {
                self.queue.pop_front();
            }
            Event::Unqueued(ix) => {
                self.queue.remove(*ix);
            }
            Event::ModeSet(mode) => {
                if self.live()
                    && let Some(modes) = self.modes.as_mut()
                {
                    modes.current_mode_id = mode.as_str().into();
                }
                self.preferences.mode = Some(mode.clone());
            }
            Event::ConfigSet { id, value } => {
                if self.live()
                    && let Some(option) = self.config.iter_mut().find(|option| &*option.id == id)
                {
                    choices::adopt(option, value.clone());
                }
                self.preferences.config.insert(id.clone(), value.clone());
            }
            Event::Chose(choices) => self.preferences = choices.clone(),
            Event::Filed(record) => self.record = Some(record.clone()),
            Event::Numbered(number) => {
                self.former.extend(self.number.replace(number.clone()));
                self.former.retain(|former| former != number);
            }
            Event::Written => self.written = true,
            Event::Rewound(at) => {
                self.changes(*at);
                self.items.truncate(*at);
                self.sent_at.retain(|ix, _| ix < at);
                self.agent_session = None;
                self.replay = Some(*at);
                self.streaming = false;
                self.queue.clear();
                self.plan = Vec::new();
                self.permission = None;
                self.flight = None;
                self.connection = Connection::Idle;
            }
            Event::Archived => {
                self.connection = Connection::Idle;
                self.streaming = false;
                self.closed = true;
                self.queue.clear();
            }
            Event::Unarchived => self.closed = false,
            Event::Renamed(name) => self.name = name.clone(),
            Event::Retitled(title) => self.title = title.clone(),
            Event::Labelled(labels) => self.labels = labels.clone(),
            Event::Drafted(draft) => self.draft = draft.clone(),
            Event::Reentered(entry) => self.entry = entry.clone(),
            Event::Adopted {
                identity,
                preferences,
            } => {
                self.identity = Some(identity.clone());
                self.preferences = preferences.clone();
            }
            Event::HistoryLoaded(history) => {
                let History {
                    items,
                    sent_at,
                    fork,
                    replay,
                    draft,
                } = history.as_ref().clone();
                self.changed_from = items.len();
                self.items = items;
                self.sent_at = sent_at;
                self.fork = fork;
                self.replay = replay;
                self.draft = draft;
                self.history_unloaded = false;
            }
            Event::Held(state) => *self = (**state).clone(),
            Event::Released => {}
            Event::HistoryUnloaded { preview } => {
                self.unloaded_preview = preview.clone();
                self.items = Vec::new();
                self.fork = None;
                self.replay = None;
                self.draft = String::new();
                self.plan = Vec::new();
                self.commands = Vec::new();
                self.config = Vec::new();
                self.modes = None;
                self.permission = None;
                self.usage = None;
                self.history_unloaded = true;
            }
        }
    }

    /// The items from `ix` on may no longer be as the file holds them.
    fn changes(&mut self, ix: usize) {
        self.changed_from = self.changed_from.min(ix);
    }

    fn apply_update(&mut self, update: &SessionUpdate) {
        match update {
            SessionUpdate::AgentMessageChunk(chunk) => {
                self.finish_thinking();
                let text = content_text(&chunk.content);
                if let Some(ChatItem::Agent(body)) = self.items.last_mut() {
                    body.push_str(&text);
                } else {
                    self.items.push(ChatItem::Agent(text));
                }
            }
            SessionUpdate::AgentThoughtChunk(chunk) => {
                let text = content_text(&chunk.content);
                if let Some(ChatItem::Thinking {
                    text: body,
                    done: false,
                }) = self.items.last_mut()
                {
                    body.push_str(&text);
                } else {
                    self.items.push(ChatItem::Thinking { text, done: false });
                }
            }
            SessionUpdate::ToolCall(call) => {
                self.finish_thinking();
                self.items.push(ChatItem::Tool {
                    id: call.tool_call_id.to_string(),
                    kind: call.kind,
                    label: call.title.clone(),
                    status: tool_status(&call.status),
                    output: tool_content_text(&call.content),
                });
            }
            SessionUpdate::ToolCallUpdate(update) => {
                let id = update.tool_call_id.to_string();
                let Some(ix) = self.items.iter().rposition(
                    |item| matches!(item, ChatItem::Tool { id: tool, .. } if *tool == id),
                ) else {
                    return;
                };
                self.changes(ix);
                let ChatItem::Tool {
                    kind,
                    label,
                    status,
                    output,
                    ..
                } = &mut self.items[ix]
                else {
                    unreachable!("rposition matched a Tool item");
                };
                if let Some(title) = &update.fields.title {
                    *label = title.clone();
                }
                if let Some(new_kind) = &update.fields.kind {
                    *kind = *new_kind;
                }
                if let Some(content) = &update.fields.content {
                    let text = tool_content_text(content);
                    if !text.is_empty() {
                        if !output.is_empty() {
                            output.push('\n');
                        }
                        output.push_str(&text);
                    }
                }
                if let Some(new_status) = &update.fields.status {
                    *status = tool_status(new_status);
                }
            }
            SessionUpdate::SessionInfoUpdate(info) => match &info.title {
                MaybeUndefined::Value(title) => self.title = title.clone(),
                MaybeUndefined::Null => self.title = String::new(),
                MaybeUndefined::Undefined => {}
            },
            SessionUpdate::AvailableCommandsUpdate(commands) => {
                self.commands = commands
                    .available_commands
                    .iter()
                    .map(|command| Command {
                        name: command.name.clone(),
                        description: command.description.clone(),
                    })
                    .collect();
            }
            // Plans arrive as full snapshots: replace, don't append.
            SessionUpdate::Plan(plan) => {
                self.plan = plan
                    .entries
                    .iter()
                    .map(|entry| {
                        let status = match entry.status {
                            PlanEntryStatus::Completed => PlanStatus::Done,
                            PlanEntryStatus::InProgress => PlanStatus::Active,
                            _ => PlanStatus::Pending,
                        };
                        (entry.content.clone(), status)
                    })
                    .collect();
            }
            SessionUpdate::CurrentModeUpdate(update) => {
                if let Some(modes) = &mut self.modes {
                    modes.current_mode_id = update.current_mode_id.clone();
                }
                self.preferences = Choices::capture(self.modes.as_ref(), &self.config);
            }
            // Reported whole, like the plan: replace, don't merge.
            SessionUpdate::ConfigOptionUpdate(update) => {
                self.config = update.config_options.clone();
                self.preferences = Choices::capture(self.modes.as_ref(), &self.config);
            }
            SessionUpdate::UsageUpdate(update) => {
                self.usage = Some(Usage {
                    used: update.used,
                    size: update.size,
                });
            }
            // The user's message is echoed when it is sent.
            _ => {}
        }
    }

    /// Add one line of the agent's own stderr to the block that carries it:
    /// one block per run of lines, coalesced the way a message chunk is.
    fn stderr(&mut self, line: &str) {
        if let Some(ChatItem::Process { output, .. }) = self.items.last_mut() {
            output.push('\n');
            output.push_str(line);
            trim_front(output, STDERR_KEEP);
            return;
        }
        self.items.push(ChatItem::Process {
            command: command_line(&self.entry),
            output: line.to_owned(),
        });
    }

    fn notice(&mut self, failed: bool, text: &str) {
        self.items.push(ChatItem::Notice {
            text: text.to_owned(),
            failed,
        });
    }

    fn finish_thinking(&mut self) {
        if let Some(ChatItem::Thinking { done, .. }) = self.items.last_mut() {
            *done = true;
        }
    }

    fn fail_running_tools(&mut self) {
        let mut first = None;
        for (ix, item) in self.items.iter_mut().enumerate() {
            if let ChatItem::Tool { status, .. } = item
                && *status == ToolStatus::Running
            {
                *status = ToolStatus::Failure;
                first.get_or_insert(ix);
            }
        }
        if let Some(first) = first {
            self.changes(first);
        }
    }
}

/// What was run, as a command line — the head of the block its output fills.
pub fn command_line(entry: &Agent) -> String {
    std::iter::once(entry.command.as_str())
        .chain(entry.args.iter().map(String::as_str))
        .collect::<Vec<_>>()
        .join(" ")
}

/// Hold `text` to `keep` bytes by dropping whole lines off the front, cutting
/// on a char boundary either way.
pub fn trim_front(text: &mut String, keep: usize) {
    if text.len() <= keep {
        return;
    }
    let mut from = text.len() - keep;
    while !text.is_char_boundary(from) {
        from += 1;
    }
    let cut = match text[from..].find('\n') {
        Some(at) => from + at + 1,
        // One line longer than the whole budget: its tail is still the part
        // that matters, and `from` is a boundary already.
        None => from,
    };
    text.drain(..cut);
}

fn tool_status(status: &ToolCallStatus) -> ToolStatus {
    match status {
        ToolCallStatus::Completed => ToolStatus::Success,
        ToolCallStatus::Failed => ToolStatus::Failure,
        _ => ToolStatus::Running,
    }
}

fn tool_content_text(content: &[ToolCallContent]) -> String {
    content
        .iter()
        .map(|c| match c {
            ToolCallContent::Content { content } => content_text(content),
            ToolCallContent::Diff(diff) => format!("edited {}", diff.path.display()),
            ToolCallContent::Terminal { .. } => "[terminal]".to_owned(),
            _ => "[content]".to_owned(),
        })
        .collect::<Vec<_>>()
        .join("\n")
}

fn content_text(block: &ContentBlock) -> String {
    match block {
        ContentBlock::Text(text) => text.text.clone(),
        _ => "[non-text content]".to_owned(),
    }
}

//! A session as the window shows it: the runtime's [`State`], kept by applying
//! the runtime's events, and what only drawing needs.

use crate::model::{
    host::Host, media::Attachment, notify, pages::Pages, project::Machine, terminal::Buffer,
};
use artifact::session::{chat::ChatItem, mode::Mode};
use bezel::{
    agent::orbs::engine::Frame,
    gpui::{App, AppContext as _, Context, Entity, Subscription, Task},
};
use cydonia_acp::proto::SessionUpdate;
use protocol::{
    agent::Interactive,
    session::{Connection, Event, State},
};
use std::{cell::RefCell, collections::BTreeMap, ops::Deref, rc::Rc, time::Instant};

/// What a session's notification tag starts with — see
/// [`ChatSession::notification_tag`].
const NOTIFICATION_TAG: &str = "session:";

/// What a session is doing, most pressing first: a space shows the least of
/// its sessions'.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Status {
    /// A permission prompt is open.
    Asking,
    /// The last turn ended in a failure, or the agent went away.
    Failed,
    /// A turn is in flight.
    Working,
    /// A turn ended while the session was not on screen — see
    /// [`ChatSession::review`].
    Review,
    Idle,
}

/// A session, by the machine it is on and the id that machine's runtime
/// gave it. Ids on two machines collide.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct SessionId {
    pub machine: Machine,
    pub id: u64,
}

/// The id alone on this machine, after its machine's on another.
impl std::fmt::Display for SessionId {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self.machine {
            Machine::Local => write!(f, "{}", self.id),
            Machine::Saved(host) => write!(f, "{host}:{}", self.id),
        }
    }
}

impl SessionId {
    /// Session `id` on this machine.
    pub fn local(id: u64) -> Self {
        Self {
            machine: Machine::Local,
            id,
        }
    }
}

pub struct ChatSession {
    /// Which session it is.
    pub session: SessionId,
    /// The runtime's state, as of the last event applied.
    pub state: State,
    /// Whether its machine is connected. A session on a machine that is not
    /// refuses input.
    pub reached: bool,
    pub terminal: Option<Entity<Buffer>>,
    /// The draft's write, waiting for typing to pause.
    pub(crate) draft_save: Option<Task<()>>,
    /// The pictures picked to go with the next message. The window's alone:
    /// the runtime keeps the draft's text, not these.
    pub attachments: Vec<Attachment>,
    /// A turn ended since the session was last drawn in front of a pane.
    pub review: bool,
    /// Whether the open permission prompt is answered for good rather than
    /// once — the checkbox beside its buttons. It picks between the `*Once`
    /// and `*Always` forms of whichever button is pressed.
    pub always: bool,
    pub(crate) last_activity: Instant,
    pub(crate) turn_started: Option<Instant>,
    pub(crate) tool_started: BTreeMap<String, Instant>,
    /// The geometry of the sidebar's orb for this session, reused tick to
    /// tick. Its own buffer: each orb on screen is filled where it is built
    /// and read back in the paint phase.
    pub mark: Rc<RefCell<Frame>>,
    /// Moved whenever the items are replaced rather than added to, so a view
    /// holding state keyed by item index lets it go.
    pub epoch: u64,
    /// Moved by every run of events applied.
    pub revision: u64,
    /// Moved when a turn starts or ends, or the items are replaced: when what
    /// a search of the session finds is worth reading again.
    pub said: u64,
    _outbox: Subscription,
}

impl Deref for ChatSession {
    type Target = State;

    fn deref(&self) -> &State {
        &self.state
    }
}

impl ChatSession {
    /// The window's copy of `session`, from its runtime's state of it.
    pub fn new(session: SessionId, state: State, cx: &mut Context<Self>) -> Self {
        let outbox = cx.observe_self({
            let mut outbox = notify::Outbox::default();
            move |chat, cx| outbox.see(chat, cx)
        });
        // The window's copy going is the session going.
        cx.on_release(move |chat: &mut Self, cx| {
            chat.stop_terminal(cx);
            Host::forget(cx, session);
        })
        .detach();
        cx.on_app_quit(|chat: &mut Self, cx| {
            chat.stop_terminal(cx);
            async {}
        })
        .detach();
        Self {
            session,
            state,
            reached: true,
            terminal: None,
            draft_save: None,
            attachments: Vec::new(),
            review: false,
            always: false,
            last_activity: Instant::now(),
            turn_started: None,
            tool_started: BTreeMap::new(),
            mark: Rc::default(),
            epoch: 0,
            revision: 0,
            said: 0,
            _outbox: outbox,
        }
    }

    /// Apply the runtime's events, in the order it made them.
    pub fn apply(&mut self, events: &[Event], cx: &mut Context<Self>) {
        for event in events {
            self.last_activity = Instant::now();
            if matches!(
                event,
                Event::Prompted { .. }
                    | Event::TurnEnded(_)
                    | Event::Lost
                    | Event::Rewound(_)
                    | Event::HistoryUnloaded { .. }
            ) {
                self.said += 1;
            }
            match event {
                Event::Prompted { .. } => {
                    self.turn_started = Some(self.last_activity);
                    self.tool_started.clear();
                }
                Event::Update(update) => {
                    if let SessionUpdate::ToolCall(call) = update.as_ref() {
                        self.tool_started
                            .entry(call.tool_call_id.to_string())
                            .or_insert_with(Instant::now);
                    }
                }
                Event::Asked(_) => self.always = false,
                // A call just made shows its server's page as it is now.
                Event::AppCalled(call) => Pages::forget(self.session.machine, &call.server, cx),
                Event::TurnEnded(_) | Event::Lost => self.review = true,
                Event::Rewound(_) => {
                    self.epoch += 1;
                    self.turn_started = None;
                    self.tool_started.clear();
                }
                Event::HistoryUnloaded { .. } => {
                    self.epoch += 1;
                    self.tool_started.clear();
                }
                _ => {}
            }
            self.state.apply(event);
        }
        self.revision += 1;
        if self.state.closed {
            self.stop_terminal(cx);
            self.terminal = None;
        }
        cx.notify();
    }

    pub fn status(&self) -> Status {
        if self.permission.is_some() {
            return Status::Asking;
        }
        let asked = self
            .items
            .iter()
            .rposition(|item| matches!(item, ChatItem::User(_)))
            .map_or(0, |at| at + 1);
        let failed = self.items[asked..]
            .iter()
            .any(|item| matches!(item, ChatItem::Notice { failed: true, .. }));
        if failed || self.connection == Connection::Lost {
            Status::Failed
        } else if self.streaming {
            Status::Working
        } else if self.review {
            Status::Review
        } else {
            Status::Idle
        }
    }

    /// The tag this session's system notifications are posted under. One per
    /// session, so a second post replaces the first, and the response carries
    /// it back — see [`crate::view::window::root::on_notification`].
    pub fn notification_tag(&self) -> String {
        format!("{NOTIFICATION_TAG}{}", self.id)
    }

    /// The id of the session a notification tag names, or `None` for a tag
    /// posted by something else.
    pub fn tagged(tag: &str) -> Option<u64> {
        tag.strip_prefix(NOTIFICATION_TAG)?.parse().ok()
    }

    pub fn accepts_input(&self) -> bool {
        if !self.reached {
            return false;
        }
        if self.mode == Mode::Terminal {
            return self.terminal.is_some();
        }
        self.resumable()
    }

    pub fn stop_terminal(&mut self, cx: &mut App) {
        if let Some(buffer) = &self.terminal {
            buffer.update(cx, |buffer, cx| buffer.stop(cx));
        }
    }

    /// Run the agent in a terminal, as `launch` says, in place of any it ran
    /// in before.
    pub fn start_terminal(&mut self, launch: Option<&Interactive>, cx: &mut Context<Self>) {
        self.stop_terminal(cx);
        self.terminal =
            Some(cx.new(|cx| Buffer::agent(self.session.machine, &self.cwd, launch, cx)));
        cx.notify();
    }

    /// Flip whether the pending prompt is answered once or for good.
    pub fn toggle_permission_always(&mut self) {
        self.always = !self.always;
    }
}

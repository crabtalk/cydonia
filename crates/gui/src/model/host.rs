//! The window's hold on this machine's [`Runtime`]: it calls the runtime,
//! hands each event to the session showing it, and drives agent processes on
//! the window's executor.

use crate::model::session::ChatSession;
use anyhow::anyhow;
use bezel::gpui::{App, AppContext as _, BorrowAppContext as _, Entity, Global, Task, WeakEntity};
use runtime::{
    Out, Runtime,
    agent::acp::{self, Event},
    session::State,
    sessions::Pump,
};
use std::{collections::HashMap, time::Duration};

/// How long a streaming session's events gather before they are applied.
const STREAM_FRAME: Duration = Duration::from_millis(120);

/// The runtime, embedded and called directly.
pub struct Host {
    pub runtime: Runtime,
    /// The session showing each id.
    chats: HashMap<u64, WeakEntity<ChatSession>>,
    /// The task driving each session's agent process. Dropping one stops it.
    drivers: HashMap<u64, Task<()>>,
}

impl Global for Host {}

impl Host {
    pub fn new(runtime: Runtime) -> Self {
        Self {
            runtime,
            chats: HashMap::new(),
            drivers: HashMap::new(),
        }
    }

    /// Run `f` on the runtime, then carry out what it asked for: its events
    /// reach the sessions showing them before this returns.
    pub fn run<T>(cx: &mut App, f: impl FnOnce(&mut Runtime) -> T) -> T {
        let (value, out) = cx.update_global(|host: &mut Self, _| {
            let value = f(&mut host.runtime);
            (value, host.runtime.take())
        });
        Self::carry(out, cx);
        value
    }

    /// The runtime's session `id`, read.
    pub fn session(cx: &App, id: u64) -> Option<&State> {
        cx.global::<Self>().runtime.session(id)
    }

    /// Show session `id`: the window's copy of it, from now on handed every
    /// event the runtime makes for it.
    pub fn show(cx: &mut App, id: u64) -> Option<Entity<ChatSession>> {
        let state = Self::run(cx, |runtime| runtime.snapshot(id))?;
        let chat = cx.new(|cx| ChatSession::new(state, cx));
        cx.global_mut::<Self>().chats.insert(id, chat.downgrade());
        Some(chat)
    }

    /// Let session `id` go, and its agent with it.
    pub fn forget(cx: &mut App, id: u64) {
        Self::run(cx, |runtime| runtime.remove(id));
        cx.global_mut::<Self>().chats.remove(&id);
    }

    fn carry(out: Vec<Out>, cx: &mut App) {
        let mut out = out.into_iter().peekable();
        while let Some(next) = out.next() {
            match next {
                Out::Event(id, event) => {
                    let mut events = vec![event];
                    while let Some(Out::Event(of, _)) = out.peek()
                        && *of == id
                    {
                        let Some(Out::Event(_, event)) = out.next() else {
                            unreachable!("peeked an event");
                        };
                        events.push(event);
                    }
                    let chat = cx
                        .global::<Self>()
                        .chats
                        .get(&id)
                        .and_then(WeakEntity::upgrade);
                    if let Some(chat) = chat {
                        chat.update(cx, |chat, cx| chat.apply(&events, cx));
                    }
                }
                Out::Pump(id, pump) => {
                    let task = Self::drive(id, pump, cx);
                    cx.global_mut::<Self>().drivers.insert(id, task);
                }
                Out::Stop(id) => {
                    cx.global_mut::<Self>().drivers.remove(&id);
                }
            }
        }
    }

    /// Await the agent's connection, then feed what it says to the runtime,
    /// a frame's worth at a time while a turn streams.
    fn drive(id: u64, mut pump: Pump, cx: &mut App) -> Task<()> {
        cx.spawn(async move |cx| {
            let opened = (&mut pump.opening)
                .await
                .unwrap_or_else(|e| Err(anyhow!("the connection task panicked: {e}")));
            let session = match opened {
                Ok(session) => session,
                Err(e) => {
                    // The process is dead, but the task reading its stderr is
                    // on the other runtime and its last line may still be in
                    // flight. One frame is what that costs.
                    cx.background_executor().timer(STREAM_FRAME).await;
                    let mut said = Vec::new();
                    while let Ok(event) = pump.events.try_recv() {
                        if let Event::Stderr(line) = event {
                            said.push(line);
                        }
                    }
                    cx.update(|cx| {
                        Self::run(cx, |runtime| {
                            runtime.unreachable(id, said, format!("{e:#}"))
                        })
                    });
                    return;
                }
            };
            if session.loaded
                && let Some(echo) = &pump.echo
            {
                acp::spend_replay(&mut pump.events, echo);
            }
            pump.echo = None;
            cx.update(|cx| Self::run(cx, |runtime| runtime.connected(id, session)));
            while let Some(event) = pump.events.recv().await {
                let mut batch = vec![event];
                while let Ok(event) = pump.events.try_recv() {
                    batch.push(event);
                }
                if cx.update(|cx| Self::run(cx, |runtime| runtime.ingest(id, batch))) {
                    cx.background_executor().timer(STREAM_FRAME).await;
                }
            }
        })
    }
}

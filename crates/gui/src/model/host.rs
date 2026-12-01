//! The window's hold on this machine's [`Runtime`]: it calls the runtime,
//! hands each session's change to the session showing it, keeps the projects'
//! events for the workspace, and polls the runtime when it says something
//! waits.

use crate::model::session::ChatSession;
use bezel::gpui::{
    App, AppContext as _, BorrowAppContext as _, Entity, Global, Subscription, Task, WeakEntity,
};
use protocol::{
    project,
    session::{Change, State},
    sessions::Handler as _,
};
use runtime::Runtime;
use std::{collections::HashMap, time::Duration};

/// How long a streaming session's changes gather before they are applied.
const STREAM_FRAME: Duration = Duration::from_millis(120);

/// The runtime, embedded and called directly.
pub struct Host {
    pub runtime: Runtime,
    /// The session showing each id.
    chats: HashMap<u64, WeakEntity<ChatSession>>,
    /// The projects' events not yet taken by the workspace.
    projects: Vec<project::Event>,
    _poll: Task<()>,
    _quit: Subscription,
}

impl Global for Host {}

impl Host {
    /// Hold `runtime` for this app: poll it whenever it wakes, and let every
    /// write it asked for land before the app quits.
    pub fn install(runtime: Runtime, cx: &mut App) {
        let wake = runtime.waker();
        let poll = cx.spawn(async move |cx| {
            loop {
                wake.notified().await;
                if cx.update(|cx| Self::run(cx, Runtime::poll)) {
                    cx.background_executor().timer(STREAM_FRAME).await;
                }
            }
        });
        let quit = cx.on_app_quit(|cx| {
            cx.global::<Self>().runtime.settle_writes();
            async {}
        });
        cx.set_global(Self {
            runtime,
            chats: HashMap::new(),
            projects: Vec::new(),
            _poll: poll,
            _quit: quit,
        });
    }

    /// Run `f` on the runtime; its sessions' changes reach the sessions
    /// showing them before this returns, and its projects' events wait for
    /// [`Self::take_projects`].
    pub fn run<T>(cx: &mut App, f: impl FnOnce(&mut Runtime) -> T) -> T {
        let (value, changes) = cx.update_global(|host: &mut Self, _| {
            let value = f(&mut host.runtime);
            let outbox = host.runtime.take();
            host.projects.extend(outbox.projects);
            (value, outbox.sessions)
        });
        Self::carry(changes, cx);
        value
    }

    /// The projects' events made since the last take, in the order they were
    /// made.
    pub fn take_projects(cx: &mut App) -> Vec<project::Event> {
        std::mem::take(&mut cx.global_mut::<Self>().projects)
    }

    /// The runtime's session `id`, read.
    pub fn session(cx: &App, id: u64) -> Option<&State> {
        cx.global::<Self>().runtime.session(id)
    }

    /// Show session `id`: the window's copy of it, from now on handed every
    /// change the runtime makes to it.
    pub fn show(cx: &mut App, id: u64) -> Option<Entity<ChatSession>> {
        let state = Self::run(cx, |runtime| runtime.show(id))?;
        let chat = cx.new(|cx| ChatSession::new(state, cx));
        cx.global_mut::<Self>().chats.insert(id, chat.downgrade());
        Some(chat)
    }

    /// Stop showing session `id`, and let the runtime's session go with it.
    pub fn forget(cx: &mut App, id: u64) {
        Self::run(cx, |runtime| runtime.remove(id));
        cx.global_mut::<Self>().chats.remove(&id);
    }

    fn carry(changes: Vec<Change>, cx: &mut App) {
        let mut changes = changes.into_iter().peekable();
        while let Some(Change { session, event }) = changes.next() {
            let mut events = vec![event];
            while let Some(next) = changes.next_if(|next| next.session == session) {
                events.push(next.event);
            }
            let chat = cx
                .global::<Self>()
                .chats
                .get(&session)
                .and_then(WeakEntity::upgrade);
            if let Some(chat) = chat {
                chat.update(cx, |chat, cx| chat.apply(&events, cx));
            }
        }
    }
}

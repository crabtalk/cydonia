//! The window's hold on this machine's [`Runtime`]: it calls the runtime,
//! hands each session's change to the session showing it, keeps the projects',
//! tables', articles', boards', canvases' and designs' events and what was sent to each
//! session for the workspace, hands each answer to a call made with a ticket
//! to whoever asked and each watched directory's change to its [`Directory`],
//! polls the runtime when it says something waits, and is the controller whose
//! window services the runtime calls.

use crate::model::{
    project::Machine,
    session::{ChatSession, SessionId},
    watch::directory::Directory,
};
use bezel::gpui::{
    App, AppContext as _, BorrowAppContext as _, Context, Entity, Global, Subscription, Task,
    WeakEntity, Window,
};
use cupola::Service;
use futures::{
    FutureExt as _,
    channel::{
        mpsc::{self, UnboundedReceiver},
        oneshot,
    },
};
use protocol::{
    agent::Agent,
    article, board, canvas,
    choices::Offers,
    design, file, project,
    session::{Change, Event},
    sessions, table,
};
use runtime::{
    Runtime,
    answer::{Answer, Response},
    windows::Controller,
};
use std::{
    cell::{Cell, RefCell},
    collections::HashMap,
    path::{Path, PathBuf},
    time::Duration,
};

/// How long a streaming session's changes gather before they are applied.
const STREAM_FRAME: Duration = Duration::from_millis(120);

/// What a poll that leaves the workspace's events waiting calls.
type OnProjects = Box<dyn Fn(&mut App)>;

/// A call made where the app could not be changed, made before the next call
/// or poll.
type Soon = Box<dyn FnOnce(&mut Runtime)>;

/// Where the answer to a call made with a ticket goes.
pub enum Reply {
    File(oneshot::Sender<file::Event>),
    Canvas(oneshot::Sender<canvas::Event>),
    Table(oneshot::Sender<table::Event>),
    Project(oneshot::Sender<project::Event>),
}

impl Reply {
    fn is_canceled(&self) -> bool {
        match self {
            Self::File(reply) => reply.is_canceled(),
            Self::Canvas(reply) => reply.is_canceled(),
            Self::Table(reply) => reply.is_canceled(),
            Self::Project(reply) => reply.is_canceled(),
        }
    }
}

impl From<oneshot::Sender<file::Event>> for Reply {
    fn from(reply: oneshot::Sender<file::Event>) -> Self {
        Self::File(reply)
    }
}

impl From<oneshot::Sender<canvas::Event>> for Reply {
    fn from(reply: oneshot::Sender<canvas::Event>) -> Self {
        Self::Canvas(reply)
    }
}

impl From<oneshot::Sender<table::Event>> for Reply {
    fn from(reply: oneshot::Sender<table::Event>) -> Self {
        Self::Table(reply)
    }
}

impl From<oneshot::Sender<project::Event>> for Reply {
    fn from(reply: oneshot::Sender<project::Event>) -> Self {
        Self::Project(reply)
    }
}

/// One call of a window service `S`, and where its answer goes.
pub type Asked<S> = (
    <S as Service>::Request,
    oneshot::Sender<Result<<S as Service>::Response, String>>,
);

/// Carry on from an answer a call is to get.
pub trait Answered<T> {
    /// Run `f` on `this` with the answer: before this returns where the
    /// answer is already in, as a [`Host::call`]'s is, and once it arrives
    /// otherwise. The task answers what `f` did, or [`Unanswered`] where
    /// `this` was gone by then.
    fn answered<E: 'static, R: Unanswered + 'static>(
        self,
        this: &mut E,
        cx: &mut Context<E>,
        f: impl FnOnce(&mut E, T, &mut Context<E>) -> R + 'static,
    ) -> Task<R>;

    /// [`Self::answered`], where what `f` does is a call of its own: the
    /// task answers that call's answer.
    fn answered_then<E: 'static, R: Unanswered + 'static>(
        self,
        this: &mut E,
        cx: &mut Context<E>,
        f: impl FnOnce(&mut E, T, &mut Context<E>) -> Task<R> + 'static,
    ) -> Task<R>;

    /// [`Self::answered`], with the window `this` is drawn in.
    fn answered_in<E: 'static, R: Unanswered + 'static>(
        self,
        this: &mut E,
        window: &mut Window,
        cx: &mut Context<E>,
        f: impl FnOnce(&mut E, T, &mut Window, &mut Context<E>) -> R + 'static,
    ) -> Task<R>;

    /// Run `f` with the answer, as [`Self::answered`] does, where no entity
    /// is to carry on.
    fn answered_in_app<R: 'static>(
        self,
        cx: &mut App,
        f: impl FnOnce(T, &mut App) -> R + 'static,
    ) -> Task<R>;
}

/// What carrying on from an answer gives where there was nothing left to
/// carry on.
pub trait Unanswered {
    fn unanswered() -> Self;
}

impl Unanswered for () {
    fn unanswered() -> Self {}
}

impl Unanswered for bool {
    fn unanswered() -> Self {
        false
    }
}

impl<T> Unanswered for Option<T> {
    fn unanswered() -> Self {
        None
    }
}

impl<T> Unanswered for Result<T, String> {
    fn unanswered() -> Self {
        Err("the window has closed".to_owned())
    }
}

impl<T: 'static> Answered<T> for Task<T> {
    fn answered<E: 'static, R: Unanswered + 'static>(
        self,
        this: &mut E,
        cx: &mut Context<E>,
        f: impl FnOnce(&mut E, T, &mut Context<E>) -> R + 'static,
    ) -> Task<R> {
        let mut task = Box::pin(self);
        if let Some(answer) = (&mut task).now_or_never() {
            return Task::ready(f(this, answer, cx));
        }
        cx.spawn(async move |this, cx| {
            let answer = task.await;
            this.update(cx, |this, cx| f(this, answer, cx))
                .unwrap_or_else(|_| R::unanswered())
        })
    }

    fn answered_then<E: 'static, R: Unanswered + 'static>(
        self,
        this: &mut E,
        cx: &mut Context<E>,
        f: impl FnOnce(&mut E, T, &mut Context<E>) -> Task<R> + 'static,
    ) -> Task<R> {
        let mut task = Box::pin(self);
        if let Some(answer) = (&mut task).now_or_never() {
            return f(this, answer, cx);
        }
        cx.spawn(async move |this, cx| {
            let answer = task.await;
            match this.update(cx, |this, cx| f(this, answer, cx)) {
                Ok(next) => next.await,
                Err(_) => R::unanswered(),
            }
        })
    }

    fn answered_in<E: 'static, R: Unanswered + 'static>(
        self,
        this: &mut E,
        window: &mut Window,
        cx: &mut Context<E>,
        f: impl FnOnce(&mut E, T, &mut Window, &mut Context<E>) -> R + 'static,
    ) -> Task<R> {
        let mut task = Box::pin(self);
        if let Some(answer) = (&mut task).now_or_never() {
            return Task::ready(f(this, answer, window, cx));
        }
        cx.spawn_in(window, async move |this, cx| {
            let answer = task.await;
            this.update_in(cx, |this, window, cx| f(this, answer, window, cx))
                .unwrap_or_else(|_| R::unanswered())
        })
    }

    fn answered_in_app<R: 'static>(
        self,
        cx: &mut App,
        f: impl FnOnce(T, &mut App) -> R + 'static,
    ) -> Task<R> {
        let mut task = Box::pin(self);
        if let Some(answer) = (&mut task).now_or_never() {
            return Task::ready(f(answer, cx));
        }
        cx.spawn(async move |cx| {
            let answer = task.await;
            cx.update(|cx| f(answer, cx))
        })
    }
}

/// The runtime, embedded and called directly.
pub struct Host {
    pub runtime: Runtime,
    /// This window, as the runtime calls its services.
    controller: Controller,
    /// The session showing each session.
    chats: HashMap<SessionId, WeakEntity<ChatSession>>,
    /// The projects' events not yet taken by the workspace.
    projects: Vec<project::Event>,
    /// The tables' events not yet taken by the workspace.
    tables: Vec<table::Event>,
    /// The articles' events not yet taken by the workspace.
    articles: Vec<article::Event>,
    /// The boards' events not yet taken by the workspace.
    boards: Vec<board::Event>,
    /// The canvases' events not yet taken by the workspace.
    canvases: Vec<canvas::Event>,
    /// The designs' events not yet taken by the workspace.
    designs: Vec<design::Event>,
    /// What was sent to each session, from any hand, not yet taken by the
    /// workspace.
    sent: Vec<(u64, String)>,
    /// Called after a poll leaves the workspace's events waiting.
    on_projects: Option<OnProjects>,
    /// Where the answer to each call still to come goes, by ticket.
    asked: HashMap<u64, Reply>,
    /// The ticket the last call was given.
    ticket: Cell<u64>,
    /// The calls made where the app could not be changed, not yet made.
    soon: RefCell<Vec<Soon>>,
    /// The directories watched, by the root each watch was given.
    pub(crate) directories: HashMap<PathBuf, WeakEntity<Directory>>,
    _poll: Task<()>,
    _quit: Subscription,
}

impl Global for Host {}

impl Host {
    /// Hold `runtime` for this app: poll it whenever it wakes, let every
    /// write it asked for land before the app quits, and answer the MCP tools
    /// from it.
    pub fn install(mut runtime: Runtime, cx: &mut App) {
        // The runtime's threads wake the poll below, and gpui's test scheduler
        // fails a test woken from another thread unless it allows parking.
        #[cfg(test)]
        cx.background_executor().allow_parking();
        let wake = runtime.waker();
        let controller = runtime.windows.attach();
        runtime.serve_tools();
        let poll = cx.spawn(async move |cx| {
            loop {
                wake.notified().await;
                let streaming = cx.update(|cx| {
                    let streaming = Self::local(cx, Runtime::poll);
                    let host = cx.global::<Self>();
                    if host.waiting()
                        && let Some(on_projects) = cx.global_mut::<Self>().on_projects.take()
                    {
                        on_projects(cx);
                        cx.global_mut::<Self>().on_projects = Some(on_projects);
                    }
                    streaming
                });
                if streaming {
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
            controller,
            chats: HashMap::new(),
            projects: Vec::new(),
            tables: Vec::new(),
            articles: Vec::new(),
            boards: Vec::new(),
            canvases: Vec::new(),
            designs: Vec::new(),
            sent: Vec::new(),
            on_projects: None,
            asked: HashMap::new(),
            ticket: Cell::new(0),
            soon: RefCell::new(Vec::new()),
            directories: HashMap::new(),
            _poll: poll,
            _quit: quit,
        });
    }

    /// Block until this machine's runtime has written and answered all it
    /// was asked, then apply what it made, as a poll does.
    #[cfg(any(test, feature = "test-support"))]
    pub fn settle(cx: &mut App) {
        let runtime = &cx.global::<Self>().runtime;
        runtime.settle_writes();
        runtime.settle_tables();
        runtime.settle_files();
        Self::local(cx, Runtime::poll);
    }

    /// Make call `request` on this machine; its sessions' changes reach the
    /// sessions showing them before this returns, and the other services'
    /// events wait for [`Self::take_projects`] and its siblings. The answer
    /// arrives on the task.
    pub fn call<R: Answer>(cx: &mut App, request: R) -> Task<Response<R>> {
        Task::ready(Self::local(cx, |runtime| runtime.answer(request)))
    }

    /// Hand on what this machine made since the last call, as after
    /// [`Self::call`].
    pub fn flush(cx: &mut App) {
        Self::local(cx, |_| ());
    }

    /// Make call `request` where the app cannot be changed, as while drawing:
    /// on this machine, before the next call or poll. Its answer is dropped.
    pub fn call_soon<R: Answer + 'static>(cx: &App, request: R) {
        let host = cx.global::<Self>();
        host.soon.borrow_mut().push(Box::new(move |runtime| {
            runtime.answer(request);
        }));
        host.runtime.waker().notify_one();
    }

    /// Run `f` on this machine's runtime, for what no service carries: its
    /// settings, its agents' offers, its apps, its tools and the sessions the
    /// window shows. What it changed is handed on as
    /// after [`Self::call`].
    pub fn local<T>(cx: &mut App, f: impl FnOnce(&mut Runtime) -> T) -> T {
        let (value, changes, changed) = cx.update_global(|host: &mut Self, _| {
            for call in host.soon.take() {
                call(&mut host.runtime);
            }
            let value = f(&mut host.runtime);
            let outbox = host.runtime.take();
            for event in outbox.projects {
                match event.ticket() {
                    Some(ticket) => {
                        if let Some(Reply::Project(reply)) = host.asked.remove(&ticket) {
                            let _ = reply.send(event);
                        }
                    }
                    None => host.projects.push(event),
                }
            }
            for event in outbox.tables {
                match event.ticket() {
                    Some(ticket) => {
                        if let Some(Reply::Table(reply)) = host.asked.remove(&ticket) {
                            let _ = reply.send(event);
                        }
                    }
                    None => host.tables.push(event),
                }
            }
            host.articles.extend(outbox.articles);
            host.boards.extend(outbox.boards);
            let mut changed = Vec::new();
            for event in outbox.files {
                match event.ticket() {
                    Some(ticket) => {
                        if let Some(Reply::File(reply)) = host.asked.remove(&ticket) {
                            let _ = reply.send(event);
                        }
                    }
                    None => changed.push(event),
                }
            }
            for event in outbox.canvases {
                match event.ticket() {
                    Some(ticket) => {
                        if let Some(Reply::Canvas(reply)) = host.asked.remove(&ticket) {
                            let _ = reply.send(event);
                        }
                    }
                    None => host.canvases.push(event),
                }
            }
            host.designs.extend(outbox.designs);
            host.sent.extend(
                outbox
                    .sessions
                    .iter()
                    .filter_map(|change| match &change.event {
                        Event::Touched { content, .. } => Some((change.session, content.clone())),
                        _ => None,
                    }),
            );
            (value, outbox.sessions, changed)
        });
        Self::carry(changes, cx);
        for event in changed {
            if let file::Event::Changed { root, .. } = event {
                let directory = cx
                    .global::<Self>()
                    .directories
                    .get(&root)
                    .and_then(WeakEntity::upgrade);
                if let Some(directory) = directory {
                    directory.update(cx, |directory, cx| directory.changed(cx));
                }
            }
        }
        value
    }

    /// Make a call answered later, a `files` read, a canvas import, a table's
    /// page or a search, made by `request` from the ticket to give it; its
    /// answer arrives on the receiver once a poll takes it, and is dropped
    /// where the receiver is gone.
    pub fn ask<R: Answer, E>(cx: &mut App, request: impl FnOnce(u64) -> R) -> oneshot::Receiver<E>
    where
        oneshot::Sender<E>: Into<Reply>,
    {
        let (reply, answer) = oneshot::channel();
        let ticket = cx.update_global(|host: &mut Self, _| {
            let ticket = host.ticket();
            host.asked.retain(|_, reply| !reply.is_canceled());
            host.asked.insert(ticket, reply.into());
            ticket
        });
        Self::call(cx, request(ticket)).detach();
        answer
    }

    /// A ticket no call has been given.
    pub fn ticket(&self) -> u64 {
        self.ticket.set(self.ticket.get() + 1);
        self.ticket.get()
    }

    /// Call `f` whenever a poll of the runtime leaves the workspace's events
    /// waiting, in place of what was called before.
    pub fn on_projects(cx: &mut App, f: impl Fn(&mut App) + 'static) {
        cx.global_mut::<Self>().on_projects = Some(Box::new(f));
    }

    /// Make this window the controller the runtime calls first: it is the
    /// one in front.
    pub fn activate(cx: &App) {
        let host = cx.global::<Self>();
        host.runtime.windows.activate(host.controller);
    }

    /// Serve window service `S` from this window: each call the runtime makes
    /// arrives on the receiver with where its answer goes. A call whose
    /// answer is dropped is refused.
    pub fn serve<S: Service>(cx: &mut App) -> UnboundedReceiver<Asked<S>> {
        let (asked, asks) = mpsc::unbounded();
        let host = cx.global::<Self>();
        host.runtime
            .windows
            .serve::<S>(host.controller, move |request| {
                let (reply, answer) = oneshot::channel();
                let sent = asked.unbounded_send((request, reply));
                async move {
                    sent.map_err(|_| "the cydonia window has closed".to_owned())?;
                    answer
                        .await
                        .map_err(|_| "the cydonia window did not answer".to_owned())?
                }
                .boxed()
            });
        asks
    }

    /// The projects' events made since the last take, in the order they were
    /// made.
    pub fn take_projects(cx: &mut App) -> Vec<project::Event> {
        std::mem::take(&mut cx.global_mut::<Self>().projects)
    }

    /// The tables' events made since the last take, in the order they were
    /// made.
    pub fn take_tables(cx: &mut App) -> Vec<table::Event> {
        std::mem::take(&mut cx.global_mut::<Self>().tables)
    }

    /// The articles' events made since the last take, in the order they were
    /// made.
    pub fn take_articles(cx: &mut App) -> Vec<article::Event> {
        std::mem::take(&mut cx.global_mut::<Self>().articles)
    }

    /// The boards' events made since the last take, in the order they were
    /// made.
    pub fn take_boards(cx: &mut App) -> Vec<board::Event> {
        std::mem::take(&mut cx.global_mut::<Self>().boards)
    }

    /// The canvases' events made since the last take, in the order they were
    /// made.
    pub fn take_canvases(cx: &mut App) -> Vec<canvas::Event> {
        std::mem::take(&mut cx.global_mut::<Self>().canvases)
    }

    /// The designs' events made since the last take, in the order they were
    /// made.
    pub fn take_designs(cx: &mut App) -> Vec<design::Event> {
        std::mem::take(&mut cx.global_mut::<Self>().designs)
    }

    /// What was sent to each session since the last take, in the order it
    /// was sent.
    pub fn take_sent(cx: &mut App) -> Vec<(u64, String)> {
        std::mem::take(&mut cx.global_mut::<Self>().sent)
    }

    /// Whether events wait for the workspace.
    fn waiting(&self) -> bool {
        !(self.projects.is_empty()
            && self.tables.is_empty()
            && self.articles.is_empty()
            && self.boards.is_empty()
            && self.canvases.is_empty()
            && self.designs.is_empty()
            && self.sent.is_empty())
    }

    /// What `agent` last offered in the project at `cwd` on this machine.
    pub fn offers(cx: &App, cwd: &Path, agent: &Agent) -> Offers {
        cx.global::<Self>().runtime.offers.get(cwd, agent)
    }

    /// What the agent offers session `id` on this machine, and what it is on.
    pub fn offering(cx: &App, id: u64) -> Offers {
        cx.global::<Self>().runtime.offering(id)
    }

    /// Show `session`: the window's copy of it, from now on handed every
    /// change the runtime makes to it. `None` for a session on another
    /// machine.
    pub fn show(cx: &mut App, session: SessionId) -> Option<Entity<ChatSession>> {
        if session.machine != Machine::Local {
            return None;
        }
        let state = Self::local(cx, |runtime| runtime.show(session.id))?;
        let chat = cx.new(|cx| ChatSession::new(session, state, cx));
        cx.global_mut::<Self>()
            .chats
            .insert(session, chat.downgrade());
        Some(chat)
    }

    /// Stop showing `session`, and let the runtime's session go with it.
    pub fn forget(cx: &mut App, session: SessionId) {
        Self::call(
            cx,
            sessions::Request::remove {
                session: session.id,
            },
        )
        .detach();
        cx.global_mut::<Self>().chats.remove(&session);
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
                .get(&SessionId::local(session))
                .and_then(WeakEntity::upgrade);
            if let Some(chat) = chat {
                chat.update(cx, |chat, cx| chat.apply(&events, cx));
            }
        }
    }
}

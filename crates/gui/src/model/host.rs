//! The window's hold on the machines it works on: this machine's [`Runtime`],
//! embedded, and each connected machine through its [`Remote`]. It calls
//! them, hands each session's change to the session showing it, keeps the
//! agents each machine announces, the projects', tables', articles', boards', canvases', designs' and films' events, each
//! connected machine's snapshots and what was sent to each session for the
//! workspace, hands each answer to a call made with a ticket to whoever asked
//! and each watched directory's change to its [`Directory`], polls the
//! runtime when it says something waits, and is the controller whose window
//! services the runtime calls.

use crate::model::{
    mirror::Mirror,
    previews::Previews,
    project::Machine,
    session::{ChatSession, SessionId},
    watch::directory::Directory,
};
use bezel::gpui::{
    App, AppContext as _, AsyncApp, BorrowAppContext as _, Context, Entity, Global, Subscription,
    Task, WeakEntity, Window,
};
use cupola::{Service, client::host::HostId};
use cydonia_server::remote::{self, Followed, Remote, Snapshot};
use futures::{
    FutureExt as _, StreamExt as _,
    channel::{
        mpsc::{self, UnboundedReceiver, UnboundedSender},
        oneshot,
    },
    stream,
};
use protocol::{
    agent::{Agent, Roster},
    app, article, board, canvas,
    choices::Offers,
    design, file, files, film, project,
    session::{Change, Connection, Event, Standing, State},
    sessions, table,
};
use runtime::{
    Runtime,
    answer::{Answer, Response},
    windows::Controller,
};
use std::{
    any::{Any, TypeId},
    cell::{Cell, RefCell},
    collections::{HashMap, HashSet},
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
    time::Duration,
};

/// How long a streaming session's changes gather before they are applied.
const STREAM_FRAME: Duration = Duration::from_millis(120);

/// What a poll that leaves the workspace's events waiting calls.
type OnProjects = Box<dyn Fn(&mut App)>;

/// A call made where the app could not be changed, made before the next call
/// or poll.
type Soon = Box<dyn FnOnce(&mut Runtime)>;

/// An answer from a connected machine, handed to whoever waits for it.
type Delivery = Box<dyn FnOnce(&mut App) + Send>;

/// A call made on a saved machine while it was not followed: sends it over
/// the link that follows it next.
type Queued = Box<dyn FnOnce(&Remote, &Answers, &App)>;

/// Where the answer to a call made with a ticket goes.
pub enum Reply {
    File(oneshot::Sender<file::Event>),
    Canvas(oneshot::Sender<canvas::Event>),
    Table(oneshot::Sender<table::Event>),
    Project(oneshot::Sender<project::Event>),
    App(oneshot::Sender<app::Event>),
}

impl Reply {
    fn is_canceled(&self) -> bool {
        match self {
            Self::File(reply) => reply.is_canceled(),
            Self::Canvas(reply) => reply.is_canceled(),
            Self::Table(reply) => reply.is_canceled(),
            Self::Project(reply) => reply.is_canceled(),
            Self::App(reply) => reply.is_canceled(),
        }
    }
}

impl From<oneshot::Sender<file::Event>> for Reply {
    fn from(reply: oneshot::Sender<file::Event>) -> Self {
        Self::File(reply)
    }
}

impl From<oneshot::Sender<app::Event>> for Reply {
    fn from(reply: oneshot::Sender<app::Event>) -> Self {
        Self::App(reply)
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

/// One call of a window service `S`: the machine whose runtime made it, the
/// request, and where its answer goes.
pub type Asked<S> = (
    Machine,
    <S as Service>::Request,
    oneshot::Sender<Result<<S as Service>::Response, String>>,
);

/// Where each window service's calls go, from this machine's runtime and
/// from every connected machine's: the sender [`Host::serve`] made, by
/// service. Clones share it.
#[derive(Clone, Default)]
pub struct Asks(Arc<Mutex<HashMap<TypeId, Box<dyn Any + Send>>>>);

impl Global for Asks {}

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

/// The runtime, embedded and called directly, and the machines connected.
pub struct Host {
    pub runtime: Runtime,
    /// This window, as the runtime calls its services.
    controller: Controller,
    /// Each connected machine.
    reached: HashMap<HostId, Reached>,
    /// The session showing each session.
    chats: HashMap<SessionId, WeakEntity<ChatSession>>,
    /// The agents each machine keeps, as it announced them, not yet taken by
    /// the workspace.
    agents: Vec<(Machine, Roster)>,
    /// What this machine's MCP servers said of their apps, not yet taken by
    /// the workspace.
    apps: Vec<(Machine, app::Event)>,
    /// The projects' events not yet taken by the workspace.
    projects: Vec<(Machine, project::Event)>,
    /// The tables' events not yet taken by the workspace.
    tables: Vec<(Machine, table::Event)>,
    /// The articles' events not yet taken by the workspace.
    articles: Vec<(Machine, article::Event)>,
    /// The boards' events not yet taken by the workspace.
    boards: Vec<(Machine, board::Event)>,
    /// The canvases' events not yet taken by the workspace.
    canvases: Vec<(Machine, canvas::Event)>,
    /// The designs' events not yet taken by the workspace.
    designs: Vec<(Machine, design::Event)>,
    /// The films' events not yet taken by the workspace.
    films: Vec<(Machine, film::Event)>,
    /// Each connected machine's snapshots not yet taken by the workspace,
    /// their sessions taken out.
    snapshots: Vec<(HostId, Box<Snapshot>)>,
    /// What was sent to each session, from any hand, not yet taken by the
    /// workspace.
    sent: Vec<(SessionId, String)>,
    /// The sessions their machines let go of, not yet taken by the
    /// workspace.
    released: Vec<SessionId>,
    /// Whether a machine connected or lost its connection, or answered what an
    /// agent offers, since the workspace last took the events.
    reach_changed: bool,
    /// The machines forgotten, not yet taken by the workspace.
    dropped: Vec<HostId>,
    /// Called after a poll leaves the workspace's events waiting.
    on_projects: Option<OnProjects>,
    /// Where the answer to each call still to come goes, by ticket.
    asked: HashMap<u64, Reply>,
    /// The ticket the last call was given.
    ticket: Cell<u64>,
    /// The calls made where the app could not be changed, not yet made.
    soon: RefCell<Vec<Soon>>,
    /// The directories watched, by their machine and the root each watch was
    /// given.
    pub(crate) directories: HashMap<(Machine, PathBuf), WeakEntity<Directory>>,
    _poll: Task<()>,
    _quit: Subscription,
}

/// A saved machine the window has followed, as it holds it.
struct Reached {
    /// The machine as it is followed, while it is.
    link: Option<Link>,
    /// Whether its connection is up.
    connected: bool,
    /// The calls made on it while it was not followed, in the order they
    /// were made.
    queued: Vec<Queued>,
    /// Where the answers to its calls go, whichever link they were sent over.
    answers: Answers,
    /// Every session it holds, as of the last change it pushed.
    states: HashMap<u64, State>,
    /// What each agent last offered, by project and agent name, as the
    /// machine answered or its sessions said.
    offers: HashMap<(PathBuf, String), Offers>,
    /// The offers asked of the machine since its last snapshot.
    asked_offers: RefCell<HashSet<(PathBuf, String)>>,
}

/// One following of a saved machine, from a connection until it is let go.
struct Link {
    remote: Arc<Remote>,
    /// Whether its first snapshot has arrived. Events the machine pushes
    /// before then, the answers to calls made with a ticket among them, are
    /// never received.
    followed: bool,
    _follow: Task<()>,
}

/// Where the answers from a saved machine go: to the link following it, to
/// be handed on after the events it pushed before them, or, while none does,
/// kept for the next.
#[derive(Clone, Default)]
struct Answers(Arc<Mutex<Pending>>);

#[derive(Default)]
struct Pending {
    link: Option<UnboundedSender<Delivery>>,
    kept: Vec<Delivery>,
}

/// What the pump of a connected machine takes in.
enum Pumped {
    Followed(Followed),
    Answered(Delivery),
}

impl Global for Host {}

impl Answers {
    /// Hand `delivery` to the link following the machine, or keep it for the
    /// next.
    fn deliver(&self, delivery: Delivery) {
        let mut pending = self.0.lock().unwrap();
        let delivery = match &pending.link {
            Some(link) => match link.unbounded_send(delivery) {
                Ok(()) => return,
                Err(failed) => failed.into_inner(),
            },
            None => delivery,
        };
        pending.link = None;
        pending.kept.push(delivery);
    }

    /// Hand every later delivery, and those kept, to `link`.
    fn link(&self, link: UnboundedSender<Delivery>) {
        let mut pending = self.0.lock().unwrap();
        for delivery in pending.kept.drain(..) {
            let _ = link.unbounded_send(delivery);
        }
        pending.link = Some(link);
    }
}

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
                    Self::hand_on(cx);
                    streaming
                });
                if streaming {
                    cx.background_executor().timer(STREAM_FRAME).await;
                }
            }
        });
        Mirror::install(cx);
        Previews::install(cx);
        let quit = cx.on_app_quit(|cx| {
            let runtime = &mut cx.global_mut::<Self>().runtime;
            runtime.attach_terminals();
            runtime.settle_writes();
            async {}
        });
        cx.set_global(Self {
            runtime,
            controller,
            reached: HashMap::new(),
            chats: HashMap::new(),
            agents: Vec::new(),
            apps: Vec::new(),
            projects: Vec::new(),
            tables: Vec::new(),
            articles: Vec::new(),
            boards: Vec::new(),
            canvases: Vec::new(),
            designs: Vec::new(),
            films: Vec::new(),
            snapshots: Vec::new(),
            sent: Vec::new(),
            released: Vec::new(),
            reach_changed: false,
            dropped: Vec::new(),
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

    /// Call what [`Self::on_projects`] was given where events wait for the
    /// workspace.
    fn hand_on(cx: &mut App) {
        if cx.global::<Self>().waiting()
            && let Some(on_projects) = cx.global_mut::<Self>().on_projects.take()
        {
            on_projects(cx);
            cx.global_mut::<Self>().on_projects = Some(on_projects);
        }
    }

    /// Make call `request` on `machine`. On this machine, its sessions'
    /// changes reach the sessions showing them before this returns, the other
    /// services' events wait for [`Self::take_projects`] and its siblings, and
    /// the answer is on the task already. On a connected machine, the answer
    /// arrives once its machine answers, after every event the machine pushed
    /// before it. A call is sent once: now where the machine is followed,
    /// else once it is followed again. One on a machine never followed, or
    /// one it fails or a restart of it lost, is never answered.
    pub fn call<R: Answer + 'static>(
        cx: &mut App,
        machine: Machine,
        request: R,
    ) -> Task<Response<R>> {
        let id = match machine {
            Machine::Local => {
                return Task::ready(Self::local(cx, |runtime| runtime.answer(request)));
            }
            Machine::Saved(id) => id,
        };
        let (reply, answer) = oneshot::channel();
        let send = move |remote: &Remote, answers: &Answers, cx: &App| {
            let sent = remote.call::<R::Service>(&request);
            let answers = answers.clone();
            cx.background_spawn(async move {
                if let Ok(response) = sent.await {
                    answers.deliver(Box::new(move |_| {
                        let _ = reply.send(response);
                    }));
                }
            })
            .detach();
        };
        let host = cx.global_mut::<Self>();
        let Some(reached) = host.reached.get_mut(&id) else {
            return cx.foreground_executor().spawn(std::future::pending());
        };
        match &reached.link {
            Some(link) if link.followed => {
                let (remote, answers) = (link.remote.clone(), reached.answers.clone());
                send(&remote, &answers, cx);
            }
            _ => reached.queued.push(Box::new(send)),
        }
        cx.foreground_executor().spawn(async move {
            match answer.await {
                Ok(response) => response,
                Err(_) => std::future::pending().await,
            }
        })
    }

    /// Hand on what this machine made since the last call, as after
    /// [`Self::call`].
    pub fn flush(cx: &mut App) {
        Self::local(cx, |_| ());
    }

    /// Make call `request` on `machine` where the app cannot be changed, as
    /// while drawing: on this machine, before the next call or poll. Its
    /// answer is dropped.
    pub fn call_soon<R: Answer + 'static>(cx: &App, machine: Machine, request: R) {
        let host = cx.global::<Self>();
        match machine {
            Machine::Local => {
                host.soon.borrow_mut().push(Box::new(move |runtime| {
                    runtime.answer(request);
                }));
                host.runtime.waker().notify_one();
            }
            Machine::Saved(id) => {
                if let Some(link) = host
                    .reached
                    .get(&id)
                    .and_then(|reached| reached.link.as_ref())
                {
                    let sent = link.remote.call::<R::Service>(&request);
                    cx.background_spawn(async move {
                        let _ = sent.await;
                    })
                    .detach();
                }
            }
        }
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
            let machine = Machine::Local;
            host.agents
                .extend(outbox.agents.map(|roster| (machine, roster)));
            for event in outbox.projects {
                host.take_project(machine, event);
            }
            for event in outbox.tables {
                host.take_table(machine, event);
            }
            host.articles
                .extend(outbox.articles.into_iter().map(|event| (machine, event)));
            host.boards
                .extend(outbox.boards.into_iter().map(|event| (machine, event)));
            let changed = outbox
                .files
                .into_iter()
                .filter_map(|event| host.take_file(event))
                .collect::<Vec<_>>();
            for event in outbox.apps {
                host.take_app(machine, event);
            }
            for event in outbox.canvases {
                host.take_canvas(machine, event);
            }
            host.designs
                .extend(outbox.designs.into_iter().map(|event| (machine, event)));
            host.films
                .extend(outbox.films.into_iter().map(|event| (machine, event)));
            host.note_sessions(machine, &outbox.sessions);
            (value, outbox.sessions, changed)
        });
        Self::carry(Machine::Local, changes, cx);
        Self::changed(Machine::Local, changed, cx);
        value
    }

    /// Keep a `projects` event for the workspace, or hand it to the call
    /// waiting on its ticket.
    fn take_project(&mut self, machine: Machine, event: project::Event) {
        match event.ticket() {
            Some(ticket) => {
                if let Some(Reply::Project(reply)) = self.asked.remove(&ticket) {
                    let _ = reply.send(event);
                }
            }
            None => self.projects.push((machine, event)),
        }
    }

    /// [`Self::take_project`] for `tables`.
    fn take_table(&mut self, machine: Machine, event: table::Event) {
        match event.ticket() {
            Some(ticket) => {
                if let Some(Reply::Table(reply)) = self.asked.remove(&ticket) {
                    let _ = reply.send(event);
                }
            }
            None => self.tables.push((machine, event)),
        }
    }

    /// [`Self::take_project`] for `canvases`.
    fn take_canvas(&mut self, machine: Machine, event: canvas::Event) {
        match event.ticket() {
            Some(ticket) => {
                if let Some(Reply::Canvas(reply)) = self.asked.remove(&ticket) {
                    let _ = reply.send(event);
                }
            }
            None => self.canvases.push((machine, event)),
        }
    }

    /// Hand an `apps` event to the call waiting on its ticket, or keep it for
    /// the workspace.
    fn take_app(&mut self, machine: Machine, event: app::Event) {
        match (event.ticket(), event) {
            (Some(ticket), event) => {
                if let Some(Reply::App(reply)) = self.asked.remove(&ticket) {
                    let _ = reply.send(event);
                }
            }
            (None, event) => self.apps.push((machine, event)),
        }
    }

    /// Hand a `files` event to the call waiting on its ticket; one carrying
    /// none is a watched directory's change, answered back.
    fn take_file(&mut self, event: file::Event) -> Option<file::Event> {
        match event.ticket() {
            Some(ticket) => {
                if let Some(Reply::File(reply)) = self.asked.remove(&ticket) {
                    let _ = reply.send(event);
                }
                None
            }
            None => Some(event),
        }
    }

    /// Keep what `changes` sent to sessions on `machine`, and the sessions
    /// it let go of, for the workspace.
    fn note_sessions(&mut self, machine: Machine, changes: &[Change]) {
        for change in changes {
            let session = SessionId {
                machine,
                id: change.session,
            };
            match &change.event {
                Event::Touched { content, .. } => self.sent.push((session, content.clone())),
                Event::Released => self.released.push(session),
                _ => {}
            }
        }
    }

    /// Hand each watched directory on `machine` its change, and the mirror
    /// the files a saved machine reported under a tracked path.
    fn changed(machine: Machine, changed: Vec<file::Event>, cx: &mut App) {
        for event in changed {
            match event {
                file::Event::Changed { root, .. } => {
                    let directory = cx
                        .global::<Self>()
                        .directories
                        .get(&(machine, root))
                        .and_then(WeakEntity::upgrade);
                    if let Some(directory) = directory {
                        directory.update(cx, |directory, cx| directory.changed(cx));
                    }
                }
                file::Event::Hashed { path, files } => {
                    if let Machine::Saved(id) = machine {
                        Mirror::hashed(cx, id, path, files);
                    }
                }
                _ => {}
            }
        }
    }

    /// Make a call answered later, a `files` read, a canvas import, a table's
    /// page or a search, made by `request` from the ticket to give it, on
    /// `machine`; its answer arrives on the receiver once it is taken from
    /// the machine, and is dropped where the receiver is gone.
    pub fn ask<R: Answer + 'static, E>(
        cx: &mut App,
        machine: Machine,
        request: impl FnOnce(u64) -> R,
    ) -> oneshot::Receiver<E>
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
        Self::call(cx, machine, request(ticket)).detach();
        answer
    }

    /// The bytes of the file at `path` on `machine`, read a chunk at a time:
    /// at most `limit + 1` of them, so a read longer than `limit` says the
    /// file is.
    pub async fn read(
        cx: &mut AsyncApp,
        machine: Machine,
        path: PathBuf,
        limit: u64,
    ) -> Result<Vec<u8>, String> {
        let mut bytes = Vec::new();
        loop {
            let (path, offset) = (path.clone(), bytes.len() as u64);
            let answer: oneshot::Receiver<file::Event> = cx.update(|cx| {
                Self::ask(cx, machine, move |ticket| files::Request::read {
                    path,
                    offset,
                    ticket,
                })
            });
            let Ok(file::Event::Read { read, .. }) = answer.await else {
                return Err("the machine did not answer".into());
            };
            let chunk = read?;
            let done = chunk.bytes.is_empty();
            bytes.extend(chunk.bytes);
            if done || bytes.len() as u64 >= chunk.total || bytes.len() as u64 > limit {
                bytes.truncate(usize::try_from(limit.saturating_add(1)).unwrap_or(usize::MAX));
                return Ok(bytes);
            }
        }
    }

    /// A ticket no call has been given.
    pub fn ticket(&self) -> u64 {
        self.ticket.set(self.ticket.get() + 1);
        self.ticket.get()
    }

    /// Call `f` whenever a poll of the runtime, or what a connected machine
    /// pushed, leaves the workspace's events waiting, in place of what was
    /// called before.
    pub fn on_projects(cx: &mut App, f: impl Fn(&mut App) + 'static) {
        cx.global_mut::<Self>().on_projects = Some(Box::new(f));
    }

    /// Make this window the controller the runtime calls first: it is the
    /// one in front.
    pub fn activate(cx: &App) {
        let host = cx.global::<Self>();
        host.runtime.windows.activate(host.controller);
    }

    /// Serve window service `S` from this window: each call this machine's
    /// runtime makes, and each a machine's runtime makes where
    /// [`Asks::register`] put `S` on its client, arrives on the receiver with
    /// its machine and where its answer goes. A call whose answer is dropped
    /// is refused.
    pub fn serve<S: Service>(cx: &mut App) -> UnboundedReceiver<Asked<S>> {
        let (asked, receiver) = mpsc::unbounded();
        let asks = Asks::of(cx);
        asks.0
            .lock()
            .unwrap()
            .insert(TypeId::of::<S>(), Box::new(asked));
        let host = cx.global::<Self>();
        host.runtime
            .windows
            .serve::<S>(host.controller, move |request| {
                asks.ask::<S>(Machine::Local, request).boxed()
            });
        receiver
    }

    /// Follow machine `id` through `remote`, in place of how it was followed
    /// before: once its snapshot is taken, the calls made on it while it was
    /// not followed are sent, then every event it pushes, the answers to
    /// calls made with a ticket among them, is kept for the workspace as this
    /// machine's are, and every answer to a call on it handed on after the
    /// events before it.
    pub fn reach(cx: &mut App, id: HostId, remote: Arc<Remote>) {
        let (sender, delivered) = mpsc::unbounded::<Delivery>();
        let following = remote.clone();
        let sending = remote.clone();
        let follow = cx.spawn(async move |cx| {
            let mut followed = following.follow();
            let Some(first) = followed.next().await else {
                return;
            };
            cx.update(|cx| {
                Self::receive(cx, id, vec![first]);
                let Some(reached) = cx.global_mut::<Self>().reached.get_mut(&id) else {
                    return;
                };
                if let Some(link) = &mut reached.link {
                    link.followed = true;
                }
                let queued = std::mem::take(&mut reached.queued);
                let answers = reached.answers.clone();
                for send in queued {
                    send(&sending, &answers, cx);
                }
            });
            let mut pumped = stream::select(
                followed.map(Pumped::Followed),
                delivered.map(Pumped::Answered),
            );
            while let Some(first) = pumped.next().await {
                let mut followed = Vec::new();
                let mut answered = Vec::new();
                let mut next = Some(first);
                while let Some(item) = next {
                    match item {
                        Pumped::Followed(item) => followed.push(item),
                        Pumped::Answered(delivery) => answered.push(delivery),
                    }
                    next = pumped.next().now_or_never().flatten();
                }
                cx.update(|cx| {
                    Self::receive(cx, id, followed);
                    for delivery in answered {
                        delivery(cx);
                    }
                });
            }
        });
        let reached = cx
            .global_mut::<Self>()
            .reached
            .entry(id)
            .or_insert_with(|| Reached {
                link: None,
                connected: false,
                queued: Vec::new(),
                answers: Answers::default(),
                states: HashMap::new(),
                offers: HashMap::new(),
                asked_offers: RefCell::new(HashSet::new()),
            });
        reached.answers.link(sender);
        reached.link = Some(Link {
            remote,
            followed: false,
            _follow: follow,
        });
    }

    /// Forget machine `id`: the calls on it are never answered, and the
    /// workspace lets go of its projects.
    pub fn drop_machine(cx: &mut App, id: HostId) {
        let host = cx.global_mut::<Self>();
        host.reached.remove(&id);
        host.dropped.push(id);
        Mirror::remove(cx, id);
        Self::hand_on(cx);
    }

    /// Stop following machine `id`. Its projects and sessions stay as they
    /// were, unconnected, and the calls on it wait, until it is followed
    /// again.
    pub fn release(cx: &mut App, id: HostId) {
        let Some(reached) = cx.global_mut::<Self>().reached.get_mut(&id) else {
            return;
        };
        reached.link = None;
        reached.connected = false;
        Self::reached_now(cx, id, false);
    }

    /// Whether machine `id`'s connection is up.
    pub fn set_connected(cx: &mut App, id: HostId, connected: bool) {
        let Some(reached) = cx.global_mut::<Self>().reached.get_mut(&id) else {
            return;
        };
        if reached.connected == connected {
            return;
        }
        reached.connected = connected;
        Self::reached_now(cx, id, connected);
        if connected {
            Mirror::connected(cx, id);
        }
    }

    /// Tell machine `id`'s sessions, and the workspace, whether it is
    /// reached.
    fn reached_now(cx: &mut App, id: HostId, connected: bool) {
        let chats: Vec<_> = cx
            .global::<Self>()
            .chats
            .iter()
            .filter(|(session, _)| session.machine == Machine::Saved(id))
            .filter_map(|(_, chat)| chat.upgrade())
            .collect();
        for chat in chats {
            chat.update(cx, |chat, cx| {
                chat.reached = connected;
                cx.notify();
            });
            // Its machine let go of the run with the connection it ran over.
            let chat = chat.read(cx);
            let session = chat.session;
            let standing = chat
                .terminal
                .as_ref()
                .and_then(|buffer| buffer.read(cx).state.standing());
            if connected && standing == Some(Standing::Running) {
                let report = sessions::Request::terminal {
                    session: session.id,
                    standing: Standing::Running,
                };
                Self::call(cx, session.machine, report).detach();
            }
        }
        cx.global_mut::<Self>().reach_changed = true;
        Self::hand_on(cx);
    }

    /// Whether `machine` is reached: this one always is, a saved one while
    /// its connection is up.
    pub fn connected(cx: &App, machine: Machine) -> bool {
        match machine {
            Machine::Local => true,
            Machine::Saved(id) => cx
                .global::<Self>()
                .reached
                .get(&id)
                .is_some_and(|reached| reached.connected && reached.link.is_some()),
        }
    }

    /// Take in what machine `id` pushed, in the order it pushed it.
    fn receive(cx: &mut App, id: HostId, followed: Vec<Followed>) {
        let machine = Machine::Saved(id);
        let mut snapshotted = false;
        let mut tracked = Vec::new();
        let (changes, changed) = cx.update_global(|host: &mut Self, _| {
            let mut changes = Vec::new();
            let mut changed = Vec::new();
            for item in followed {
                match item {
                    Followed::Snapshot(mut snapshot) => {
                        let states = std::mem::take(&mut snapshot.sessions);
                        if let Some(reached) = host.reached.get_mut(&id) {
                            reached.states.clear();
                            reached.asked_offers.get_mut().clear();
                            for state in states {
                                reached.offered(&state);
                                changes.push(Change {
                                    session: state.id,
                                    event: Event::Held(Box::new(state.clone())),
                                });
                                reached.states.insert(state.id, state);
                            }
                        }
                        tracked = std::mem::take(&mut snapshot.files.tracked);
                        host.snapshots.push((id, snapshot));
                        snapshotted = true;
                    }
                    Followed::Event(event) => match *event {
                        remote::Event::Agents(roster) => host.agents.push((machine, roster)),
                        remote::Event::Session(change) => {
                            if let Some(reached) = host.reached.get_mut(&id) {
                                reached.apply(&change);
                            }
                            host.note_sessions(machine, std::slice::from_ref(&change));
                            changes.push(change);
                        }
                        remote::Event::Project(event) => host.take_project(machine, event),
                        remote::Event::Table(event) => host.take_table(machine, event),
                        remote::Event::Article(event) => host.articles.push((machine, event)),
                        remote::Event::Board(event) => host.boards.push((machine, event)),
                        remote::Event::Canvas(event) => host.take_canvas(machine, event),
                        remote::Event::Design(event) => host.designs.push((machine, event)),
                        remote::Event::Film(event) => host.films.push((machine, event)),
                        remote::Event::App(event) => host.take_app(machine, event),
                        remote::Event::File(event) => changed.extend(host.take_file(event)),
                    },
                }
            }
            (changes, changed)
        });
        Self::carry(machine, changes, cx);
        if snapshotted {
            Mirror::snapshot(cx, id, tracked);
        }
        Self::changed(machine, changed, cx);
        Self::hand_on(cx);
    }

    /// The agents each machine announced since the last take, oldest first.
    pub fn take_agents(cx: &mut App) -> Vec<(Machine, Roster)> {
        std::mem::take(&mut cx.global_mut::<Self>().agents)
    }

    /// What the MCP servers said of their apps since the last take, oldest
    /// first, each with its machine.
    pub fn take_apps(cx: &mut App) -> Vec<(Machine, app::Event)> {
        std::mem::take(&mut cx.global_mut::<Self>().apps)
    }

    /// The projects' events made since the last take, in the order they were
    /// made, each with its machine.
    pub fn take_projects(cx: &mut App) -> Vec<(Machine, project::Event)> {
        std::mem::take(&mut cx.global_mut::<Self>().projects)
    }

    /// The tables' events made since the last take, in the order they were
    /// made, each with its machine.
    pub fn take_tables(cx: &mut App) -> Vec<(Machine, table::Event)> {
        std::mem::take(&mut cx.global_mut::<Self>().tables)
    }

    /// The articles' events made since the last take, in the order they were
    /// made, each with its machine.
    pub fn take_articles(cx: &mut App) -> Vec<(Machine, article::Event)> {
        std::mem::take(&mut cx.global_mut::<Self>().articles)
    }

    /// The boards' events made since the last take, in the order they were
    /// made, each with its machine.
    pub fn take_boards(cx: &mut App) -> Vec<(Machine, board::Event)> {
        std::mem::take(&mut cx.global_mut::<Self>().boards)
    }

    /// The canvases' events made since the last take, in the order they were
    /// made, each with its machine.
    pub fn take_canvases(cx: &mut App) -> Vec<(Machine, canvas::Event)> {
        std::mem::take(&mut cx.global_mut::<Self>().canvases)
    }

    /// The designs' events made since the last take, in the order they were
    /// made, each with its machine.
    pub fn take_designs(cx: &mut App) -> Vec<(Machine, design::Event)> {
        std::mem::take(&mut cx.global_mut::<Self>().designs)
    }

    /// The films' events made since the last take, in the order they were
    /// made.
    pub fn take_films(cx: &mut App) -> Vec<(Machine, film::Event)> {
        std::mem::take(&mut cx.global_mut::<Self>().films)
    }

    /// The connected machines' snapshots taken since the last take, oldest
    /// first, their sessions held by [`Self::sessions_of`].
    pub fn take_snapshots(cx: &mut App) -> Vec<(HostId, Box<Snapshot>)> {
        std::mem::take(&mut cx.global_mut::<Self>().snapshots)
    }

    /// What was sent to each session since the last take, in the order it
    /// was sent.
    pub fn take_sent(cx: &mut App) -> Vec<(SessionId, String)> {
        std::mem::take(&mut cx.global_mut::<Self>().sent)
    }

    /// The sessions their machines let go of since the last take.
    pub fn take_released(cx: &mut App) -> Vec<SessionId> {
        std::mem::take(&mut cx.global_mut::<Self>().released)
    }

    /// The machines forgotten since the last take.
    pub fn take_dropped(cx: &mut App) -> Vec<HostId> {
        std::mem::take(&mut cx.global_mut::<Self>().dropped)
    }

    /// Whether a machine connected or lost its connection, or answered what an
    /// agent offers, since the last take.
    pub fn take_reach_changed(cx: &mut App) -> bool {
        std::mem::take(&mut cx.global_mut::<Self>().reach_changed)
    }

    /// Whether events wait for the workspace.
    fn waiting(&self) -> bool {
        !(self.agents.is_empty()
            && self.projects.is_empty()
            && self.tables.is_empty()
            && self.articles.is_empty()
            && self.boards.is_empty()
            && self.canvases.is_empty()
            && self.designs.is_empty()
            && self.films.is_empty()
            && self.snapshots.is_empty()
            && self.sent.is_empty()
            && self.released.is_empty()
            && self.dropped.is_empty()
            && !self.reach_changed)
    }

    /// Every session connected machine `id` holds, by id, with the
    /// directory it runs in.
    pub fn sessions_of(cx: &App, id: HostId) -> Vec<(u64, PathBuf)> {
        cx.global::<Self>()
            .reached
            .get(&id)
            .map(|reached| {
                reached
                    .states
                    .values()
                    .map(|state| (state.id, state.cwd.clone()))
                    .collect()
            })
            .unwrap_or_default()
    }

    /// What `agent` last offered in the project at `cwd` on `machine`. On a
    /// connected machine, what it said when last asked: the first read of
    /// each answers nothing and asks the machine, and its answer, once in,
    /// notifies the workspace.
    pub fn offers(cx: &App, machine: Machine, cwd: &Path, agent: &Agent) -> Offers {
        let host = cx.global::<Self>();
        let id = match machine {
            Machine::Local => return host.runtime.offers.get(cwd, agent),
            Machine::Saved(id) => id,
        };
        let Some(reached) = host.reached.get(&id) else {
            return Offers::default();
        };
        let key = (cwd.to_path_buf(), agent.name.clone());
        if let Some(offers) = reached.offers.get(&key) {
            return offers.clone();
        }
        if let Some(link) = &reached.link
            && reached.asked_offers.borrow_mut().insert(key.clone())
        {
            let sent = link
                .remote
                .call::<sessions::Service>(&sessions::Request::offers {
                    cwd: key.0.clone(),
                    agent: agent.clone(),
                });
            let answers = reached.answers.clone();
            cx.background_spawn(async move {
                let Ok(sessions::Response::offers(offers)) = sent.await else {
                    return;
                };
                answers.deliver(Box::new(move |cx: &mut App| {
                    let host = cx.global_mut::<Self>();
                    if let Some(reached) = host.reached.get_mut(&id) {
                        reached.offers.entry(key).or_insert(offers);
                    }
                    host.reach_changed = true;
                    Self::hand_on(cx);
                }));
            })
            .detach();
        }
        Offers::default()
    }

    /// What the agent offers `session`, and what it is on.
    pub fn offering(cx: &App, session: SessionId) -> Offers {
        let host = cx.global::<Self>();
        match session.machine {
            Machine::Local => host.runtime.offering(session.id),
            Machine::Saved(id) => {
                let Some(state) = host
                    .reached
                    .get(&id)
                    .and_then(|reached| reached.states.get(&session.id))
                else {
                    return Offers::default();
                };
                state.offering(&Self::offers(cx, session.machine, &state.cwd, &state.entry))
            }
        }
    }

    /// Show `session`: the window's copy of it, from now on handed every
    /// change its machine makes to it. `None` for a session its machine does
    /// not hold.
    pub fn show(cx: &mut App, session: SessionId) -> Option<Entity<ChatSession>> {
        let state = match session.machine {
            Machine::Local => Self::local(cx, |runtime| runtime.show(session.id))?,
            Machine::Saved(id) => cx
                .global::<Self>()
                .reached
                .get(&id)?
                .states
                .get(&session.id)?
                .clone(),
        };
        let reached = Self::connected(cx, session.machine);
        let chat = cx.new(|cx| {
            let mut chat = ChatSession::new(session, state, cx);
            chat.reached = reached;
            chat
        });
        cx.global_mut::<Self>()
            .chats
            .insert(session, chat.downgrade());
        Some(chat)
    }

    /// Stop showing `session`; on this machine, let the runtime's session go
    /// with it.
    pub fn forget(cx: &mut App, session: SessionId) {
        if session.machine == Machine::Local {
            Self::call(
                cx,
                Machine::Local,
                sessions::Request::remove {
                    session: session.id,
                },
            )
            .detach();
        }
        cx.global_mut::<Self>().chats.remove(&session);
    }

    fn carry(machine: Machine, changes: Vec<Change>, cx: &mut App) {
        let mut changes = changes.into_iter().peekable();
        while let Some(Change { session, event }) = changes.next() {
            let mut events = vec![event];
            while let Some(next) = changes.next_if(|next| next.session == session) {
                events.push(next.event);
            }
            let chat = cx
                .global::<Self>()
                .chats
                .get(&SessionId {
                    machine,
                    id: session,
                })
                .and_then(WeakEntity::upgrade);
            if let Some(chat) = chat {
                chat.update(cx, |chat, cx| chat.apply(&events, cx));
            }
        }
    }
}

impl Asks {
    /// The app's, made on first use.
    pub fn of(cx: &mut App) -> Self {
        cx.default_global::<Self>().clone()
    }

    /// Answer `S` on machine `id`'s `client` as this machine's runtime is
    /// answered: by the handler [`Host::serve`] gave, with the machine.
    pub fn register<S: Service>(&self, id: HostId, client: &cupola::Client) {
        let asks = self.clone();
        client.register::<S, _, _>(move |request| {
            asks.ask::<S>(Machine::Saved(id), request)
                .map(|answer| answer.map_err(anyhow::Error::msg))
        });
    }

    /// Hand `machine`'s call `request` to the window's handler of `S`,
    /// answered once it answers.
    fn ask<S: Service>(
        &self,
        machine: Machine,
        request: S::Request,
    ) -> impl Future<Output = Result<S::Response, String>> + Send + use<S> {
        let (reply, answer) = oneshot::channel();
        let sent = match self.0.lock().unwrap().get(&TypeId::of::<S>()) {
            Some(asked) => asked
                .downcast_ref::<UnboundedSender<Asked<S>>>()
                .expect("a window service's sender is of its service")
                .unbounded_send((machine, request, reply))
                .map_err(|_| "the cydonia window has closed".to_owned()),
            None => Err(format!("the cydonia window does not serve {}", S::NAME)),
        };
        async move {
            sent?;
            answer
                .await
                .map_err(|_| "the cydonia window did not answer".to_owned())?
        }
    }
}

impl Reached {
    /// Apply a change the machine made to one of its sessions.
    fn apply(&mut self, change: &Change) {
        match &change.event {
            Event::Held(state) => {
                self.offered(state);
                self.states.insert(change.session, (**state).clone());
            }
            Event::Released => {
                self.states.remove(&change.session);
            }
            event => {
                if let Some(state) = self.states.get_mut(&change.session) {
                    state.apply(event);
                    if matches!(event, Event::Connected { .. }) {
                        let state = state.clone();
                        self.offered(&state);
                    }
                }
            }
        }
    }

    /// Keep what `state`'s agent offers, where it is connected.
    fn offered(&mut self, state: &State) {
        if state.connection == Connection::Live {
            self.offers.insert(
                (state.cwd.clone(), state.entry.name.clone()),
                Offers {
                    modes: state.modes.clone(),
                    config: state.config.clone(),
                },
            );
        }
    }
}

//! The saved hosts and one [`Session`] per connected host: an embedder gets a
//! host's [`Client`] only from a [`Controller`], and learns each host's
//! [`HostStatus`] from it.

use std::{
    collections::HashMap,
    path::PathBuf,
    pin::{Pin, pin},
    sync::{Arc, Mutex, Weak},
    task::{Context, Poll},
};

use anyhow::Context as _;
use futures::{
    FutureExt as _, Stream, StreamExt as _,
    channel::mpsc::{self, UnboundedReceiver, UnboundedSender},
    future::{AbortHandle, Abortable, BoxFuture, Either, select},
};

pub use crate::client::controller::hosts::{Reach, Saved};
use crate::{
    Client, Runner, Spawner,
    client::{
        controller::hosts::Hosts,
        host::HostId,
        local::Local,
        session::{Heartbeat, Link, Mode, Session, Status, Transport},
        ssh::{Delegate, Remote},
    },
};

mod hosts;

/// What a controller opens a host's connections through.
pub trait Connector: Send + Sync + 'static {
    type Transport: Transport;

    /// The transport of a new session to the host `reach` names, reporting
    /// to `progress` the step it is on while it opens a link.
    fn transport(&self, reach: &Reach, progress: Progress) -> anyhow::Result<Self::Transport>;

    /// Registers on `client`, host `host`'s, the services it answers the
    /// server with. Called on every new client before its session first opens.
    fn serve(&self, host: HostId, client: &Client) {
        let _ = (host, client);
    }
}

/// Connects one [`Route`] per session, with one delegate for every host.
pub struct Delegated<D> {
    delegate: Arc<D>,
}

/// The transport a [`Reach`] names.
pub enum Route<D> {
    Ssh(Remote<D>),
    Local(Local<D>),
}

/// Keeps the saved hosts and the session of every connected host. Clones
/// share them.
pub struct Controller<C: Connector> {
    inner: Arc<Inner<C>>,
}

/// A host's [`Status`], the step its transport is on while it connects, and
/// why it is disconnected when its session ended on its own.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HostStatus {
    status: Status,
    /// Set only with [`Status::Connecting`] and [`Status::Reconnecting`],
    /// and cleared by the session's next status.
    step: Option<Step>,
    /// Set only with [`Status::Disconnected`].
    failure: Option<String>,
}

/// What a host's transport is doing while it opens a link.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Step {
    /// Opening the connection to the host.
    Connecting,
    /// Reading the host's platform and the server binary installed there.
    Checking,
    /// Getting a server binary for the host's platform from the delegate.
    Fetching,
    /// Copying the server binary to the host.
    Uploading,
    /// Starting the server on the host.
    Starting,
}

/// Where a transport reports the [`Step`] it is on, to its host's
/// [`HostStatus`]: the step stands until the host is connected or
/// disconnected.
#[derive(Clone)]
pub struct Progress(Option<Arc<dyn Fn(Step) + Send + Sync>>);

/// Every host's status change, from the time [`Controller::statuses`] was
/// called. Ends when the controller and every clone of it are dropped.
pub struct Changes {
    receiver: UnboundedReceiver<(HostId, HostStatus)>,
}

/// Locks are taken in field order: `live`, then `clients`, then `hosts`,
/// then `watch`.
struct Inner<C: Connector> {
    live: Mutex<HashMap<HostId, Live<C::Transport>>>,
    /// Each host's client, kept from its first session until the host is
    /// removed.
    clients: Mutex<HashMap<HostId, Kept>>,
    hosts: Mutex<Hosts>,
    watch: Mutex<Watch>,
    connector: C,
    heartbeat: Heartbeat,
    version: u32,
    spawner: Spawner,
}

/// A connected host's session. Dropping it stops the session.
struct Live<T: Transport> {
    session: Arc<Session<T>>,
    abort: AbortHandle,
}

/// A host's client, answering the server's requests on the controller's
/// runner. Dropping it closes the client.
struct Kept {
    client: Client,
    abort: AbortHandle,
}

struct Watch {
    /// A host missing here is [`Status::Disconnected`] without a failure.
    statuses: HashMap<HostId, HostStatus>,
    /// The step each connecting host's transport last reported, which may
    /// come before its session's status does.
    steps: HashMap<HostId, Step>,
    subscribers: Vec<UnboundedSender<(HostId, HostStatus)>>,
}

impl<D: Delegate> Delegated<D> {
    pub fn new(delegate: D) -> Self {
        Self {
            delegate: Arc::new(delegate),
        }
    }
}

impl<D: Delegate> Connector for Delegated<D> {
    type Transport = Route<Arc<D>>;

    fn transport(&self, reach: &Reach, progress: Progress) -> anyhow::Result<Self::Transport> {
        Ok(match reach {
            Reach::Ssh(host) => Route::Ssh(
                Remote::new(host.clone(), self.delegate.clone())
                    .with_context(|| format!("prepare ssh to {host}"))?
                    .with_progress(progress),
            ),
            Reach::Local => Route::Local(Local::new(self.delegate.clone())),
        })
    }

    fn serve(&self, host: HostId, client: &Client) {
        self.delegate.serve(host, client);
    }
}

impl<D: Delegate> Transport for Route<D> {
    fn open(&self, mode: Mode) -> BoxFuture<'_, anyhow::Result<Link>> {
        match self {
            Self::Ssh(remote) => remote.open(mode),
            Self::Local(local) => local.open(mode),
        }
    }
}

impl<C: Connector> Controller<C> {
    /// A controller over the hosts saved at `path`, which every change to
    /// them replaces whole, whose clients speak protocol `version`. Sessions
    /// run only while the runner is polled; it completes once every clone of
    /// the controller is dropped.
    pub fn open(
        path: impl Into<PathBuf>,
        connector: C,
        heartbeat: Heartbeat,
        version: u32,
    ) -> anyhow::Result<(Self, Runner)> {
        let hosts = Hosts::load(path.into())?;
        let (spawner, runner) = Runner::new();
        let inner = Inner {
            live: Mutex::default(),
            clients: Mutex::default(),
            hosts: Mutex::new(hosts),
            watch: Mutex::new(Watch {
                statuses: HashMap::new(),
                steps: HashMap::new(),
                subscribers: Vec::new(),
            }),
            connector,
            heartbeat,
            version,
            spawner,
        };
        Ok((
            Self {
                inner: Arc::new(inner),
            },
            runner,
        ))
    }

    /// In the order they were added.
    pub fn hosts(&self) -> Vec<Saved> {
        self.inner.hosts.lock().unwrap().list().to_vec()
    }

    /// Fails for an empty name, and when the file cannot be written.
    pub fn add(&self, name: &str, reach: impl Into<Reach>) -> anyhow::Result<HostId> {
        self.inner.hosts.lock().unwrap().add(name, reach.into())
    }

    /// Fails for an empty name, an unknown host, and when the file cannot be
    /// written.
    pub fn rename(&self, id: HostId, name: &str) -> anyhow::Result<()> {
        self.inner.hosts.lock().unwrap().rename(id, name)
    }

    /// Disconnects the host, as [`Controller::disconnect`] does, closes its
    /// client, and forgets it: a request through a clone of the client that
    /// a caller still holds fails with [`Error::Closed`](crate::Error::Closed).
    /// Fails for an unknown host, and when the file cannot be written; the
    /// host stays as it was then.
    pub fn remove(&self, id: HostId) -> anyhow::Result<()> {
        let mut live = self.inner.live.lock().unwrap();
        let mut clients = self.inner.clients.lock().unwrap();
        self.inner.hosts.lock().unwrap().remove(id)?;
        let gone = live.remove(&id);
        let closed = clients.remove(&id);
        drop(clients);
        let mut watch = self.inner.watch.lock().unwrap();
        watch.set(id, Status::Disconnected.into());
        watch.statuses.remove(&id);
        watch.steps.remove(&id);
        drop(watch);
        drop(live);
        drop(gone);
        drop(closed);
        Ok(())
    }

    /// The host's client, the one every caller gets until the host is
    /// removed, with a session running it. A call while the host has no
    /// session starts one on the [`Runner`]; requests made while none is
    /// connected go out once one is. A session after the first reattaches
    /// the client to the server it was attached to where that one still
    /// runs, so what it sent there is carried out there once. The server's
    /// requests to the client are answered until the host is removed.
    pub fn client(&self, id: HostId) -> anyhow::Result<Client> {
        let mut live = self.inner.live.lock().unwrap();
        if let Some(running) = live.get(&id) {
            return Ok(running.session.client().clone());
        }
        let reach = self
            .inner
            .hosts
            .lock()
            .unwrap()
            .get(id)
            .with_context(|| format!("no host {id}"))?
            .reach()
            .clone();
        let progress = Inner::progress(Arc::downgrade(&self.inner), id);
        let transport = self.inner.connector.transport(&reach, progress)?;
        let client = self
            .inner
            .clients
            .lock()
            .unwrap()
            .entry(id)
            .or_insert_with(|| {
                let (client, handlers) = Client::new(self.inner.version);
                self.inner.connector.serve(id, &client);
                let (abort, registration) = AbortHandle::new_pair();
                self.inner
                    .spawner
                    .spawn(Abortable::new(handlers, registration).map(drop));
                Kept { client, abort }
            })
            .client
            .clone();
        let session = Session::with_heartbeat(client.clone(), transport, self.inner.heartbeat);
        let session = Arc::new(session);
        let (abort, registration) = AbortHandle::new_pair();
        let serve = Inner::serve(Arc::downgrade(&self.inner), id, session.clone());
        self.inner
            .spawner
            .spawn(Abortable::new(serve, registration).map(drop));
        live.insert(id, Live { session, abort });
        Ok(client)
    }

    /// Stops the host's session, if it has one. Its client stays: requests
    /// through it wait for the host's next session. A session that ends on
    /// its own leaves its client the same way.
    pub fn disconnect(&self, id: HostId) {
        let mut live = self.inner.live.lock().unwrap();
        if let Some(gone) = live.remove(&id) {
            let mut watch = self.inner.watch.lock().unwrap();
            watch.steps.remove(&id);
            watch.set(id, Status::Disconnected.into());
            drop(watch);
            drop(live);
            drop(gone);
        }
    }

    /// What `read` makes of the transport of the host's session, while it has
    /// one. `read` runs with the controller's sessions locked.
    pub fn with_transport<R>(
        &self,
        id: HostId,
        read: impl FnOnce(&C::Transport) -> R,
    ) -> Option<R> {
        let live = self.inner.live.lock().unwrap();
        live.get(&id)
            .map(|running| read(running.session.transport()))
    }

    pub fn status(&self, id: HostId) -> HostStatus {
        self.inner.watch.lock().unwrap().status(id)
    }

    /// Every saved host's status now, in the order they were added, and the
    /// changes after.
    pub fn statuses(&self) -> (Vec<(HostId, HostStatus)>, Changes) {
        let hosts = self.inner.hosts.lock().unwrap();
        let mut watch = self.inner.watch.lock().unwrap();
        let now = hosts
            .list()
            .iter()
            .map(|saved| (saved.id(), watch.status(saved.id())))
            .collect();
        let (sender, receiver) = mpsc::unbounded();
        watch.subscribers.push(sender);
        (now, Changes { receiver })
    }
}

impl<C: Connector> Clone for Controller<C> {
    fn clone(&self) -> Self {
        Self {
            inner: self.inner.clone(),
        }
    }
}

impl<C: Connector> Inner<C> {
    /// Where host `id`'s transport reports its steps.
    fn progress(inner: Weak<Self>, id: HostId) -> Progress {
        Progress(Some(Arc::new(move |step| {
            let Some(inner) = inner.upgrade() else {
                return;
            };
            let mut watch = inner.watch.lock().unwrap();
            watch.steps.insert(id, step);
            let status = watch.status(id);
            if matches!(status.status, Status::Connecting | Status::Reconnecting) {
                watch.set(id, status);
            }
        })))
    }

    /// Runs `session`, passing its statuses on while it is the host's, and
    /// disconnects the host with the session's error when it ends.
    async fn serve(inner: Weak<Self>, id: HostId, session: Arc<Session<C::Transport>>) {
        let statuses = session.statuses();
        let forward = statuses.for_each(|status| {
            if let Some(inner) = inner.upgrade() {
                inner.publish(id, &session, status.into());
            }
            futures::future::ready(())
        });
        let failure = match select(pin!(session.run()), pin!(forward)).await {
            Either::Left((Err(error), _)) => Some(format!("{error:#}")),
            Either::Right(_) => None,
        };
        if let Some(inner) = inner.upgrade() {
            inner.ended(id, &session, failure);
        }
    }

    fn publish(&self, id: HostId, session: &Arc<Session<C::Transport>>, status: HostStatus) {
        let live = self.live.lock().unwrap();
        if Self::holds(&live, id, session) {
            self.watch.lock().unwrap().set(id, status);
        }
    }

    fn ended(&self, id: HostId, session: &Arc<Session<C::Transport>>, failure: Option<String>) {
        let mut live = self.live.lock().unwrap();
        if Self::holds(&live, id, session) {
            let gone = live.remove(&id);
            let status = HostStatus {
                status: Status::Disconnected,
                step: None,
                failure,
            };
            let mut watch = self.watch.lock().unwrap();
            watch.steps.remove(&id);
            watch.set(id, status);
            drop(watch);
            drop(live);
            drop(gone);
        }
    }

    /// Whether `session` is the host's live one.
    fn holds(
        live: &HashMap<HostId, Live<C::Transport>>,
        id: HostId,
        session: &Arc<Session<C::Transport>>,
    ) -> bool {
        live.get(&id)
            .is_some_and(|running| Arc::ptr_eq(&running.session, session))
    }
}

impl HostStatus {
    pub fn status(&self) -> Status {
        self.status
    }

    /// What the host's transport is doing while it connects.
    pub fn step(&self) -> Option<Step> {
        self.step
    }

    /// The error the host's session ended with, when it ended on its own.
    pub fn failure(&self) -> Option<&str> {
        self.failure.as_deref()
    }
}

impl From<Status> for HostStatus {
    fn from(status: Status) -> Self {
        Self {
            status,
            step: None,
            failure: None,
        }
    }
}

impl Progress {
    /// Reports nowhere: for a transport no controller made.
    pub fn none() -> Self {
        Self(None)
    }

    pub fn report(&self, step: Step) {
        if let Some(report) = &self.0 {
            report(step);
        }
    }
}

impl<T: Transport> Drop for Live<T> {
    fn drop(&mut self) {
        self.abort.abort();
    }
}

impl Drop for Kept {
    fn drop(&mut self) {
        self.abort.abort();
        self.client.close();
    }
}

impl Watch {
    fn status(&self, id: HostId) -> HostStatus {
        self.statuses
            .get(&id)
            .cloned()
            .unwrap_or_else(|| Status::Disconnected.into())
    }

    /// Sets the host's status, with the step its transport reported while
    /// it connects.
    fn set(&mut self, id: HostId, mut status: HostStatus) {
        status.step = match status.status {
            Status::Connecting | Status::Reconnecting => self.steps.get(&id).copied(),
            Status::Connected => {
                self.steps.remove(&id);
                None
            }
            Status::Disconnected => None,
        };
        if self.status(id) == status {
            return;
        }
        self.statuses.insert(id, status.clone());
        self.subscribers
            .retain(|sender| sender.unbounded_send((id, status.clone())).is_ok());
    }
}

impl Stream for Changes {
    type Item = (HostId, HostStatus);

    fn poll_next(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Option<Self::Item>> {
        self.receiver.poll_next_unpin(cx)
    }
}

//! One side of a connection, client or server alike: the services it
//! answers, its requests to the services the other side answers, and the
//! events each side pushes, all over one [`Peer`].

use std::{
    collections::{HashMap, HashSet},
    future::Future,
    marker::PhantomData,
    pin::Pin,
    sync::{Arc, Mutex, Weak},
    task::{Context, Poll},
};

use futures::{
    FutureExt, Stream, StreamExt,
    channel::{
        mpsc::{self, UnboundedReceiver, UnboundedSender},
        oneshot,
    },
    future::BoxFuture,
};

use crate::{
    Error,
    endpoint::peer::Peer,
    wire::{Envelope, Fault, Kind, payload},
};

pub use crate::endpoint::{
    connection::{Attachment, Connection},
    runner::{Runner, Spawner},
    service::Service,
};

mod connection;
pub(crate) mod peer;
mod runner;
mod service;

type Handler =
    Arc<dyn Fn(Vec<u8>, Attachment) -> BoxFuture<'static, Result<Vec<u8>, Fault>> + Send + Sync>;

/// A response payload, or why there is none.
enum Answer {
    Payload(Vec<u8>),
    Fault(Fault),
    Restarted,
}

/// A request sent: where its answer arrives, the epoch it was sent in and
/// its id.
struct Sent {
    receiver: oneshot::Receiver<Answer>,
    epoch: Epoch,
    id: u64,
}

/// What a subscription to a service's events is handed.
enum Pushed {
    Event(Vec<u8>),
    Restarted,
}

/// Which peer, of those started afresh one after another, a request was
/// exchanged with. A response answered under one epoch came from that peer,
/// and an answer is sent only within the epoch its request arrived in.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Epoch(u64);

/// Requests waiting for their answers, and the epoch requests are sent and
/// answered in.
#[derive(Default)]
struct Calls {
    epoch: u64,
    waiting: HashMap<u64, oneshot::Sender<Answer>>,
    /// The requests waiting that belong to the epoch they were sent in.
    bound: HashSet<u64>,
    /// Set by [`Endpoint::close`]; never unset.
    closed: bool,
}

/// One subscription to a service's events.
struct Subscriber {
    sender: UnboundedSender<Pushed>,
    /// The request whose answer the subscription waits for, handed none of
    /// the events that arrive before it.
    after: Option<u64>,
}

/// Locks are taken in field order: `subscribers`, then `calls`, then the
/// peer's own.
pub(crate) struct Endpoint {
    subscribers: Mutex<HashMap<&'static str, Vec<Subscriber>>>,
    calls: Mutex<Calls>,
    peer: Peer,
    handlers: Mutex<HashMap<&'static str, Handler>>,
    spawner: Spawner,
}

/// Typed access to one service the other side answers.
pub struct Handle<S> {
    endpoint: Arc<Endpoint>,
    service: PhantomData<fn() -> S>,
}

/// Pushes one service's events to the other side. Holds its side weakly.
pub struct Emitter<S> {
    endpoint: Weak<Endpoint>,
    service: PhantomData<fn() -> S>,
}

/// The events the other side pushes for one service from the time
/// [`Handle::events`] was called. Yields [`Error::Restarted`] once each time
/// the server is started afresh, where the events of the one before end and
/// the new one's begin. Ends when the client is closed, or its side and every
/// handle from it are dropped.
pub struct Events<S> {
    receiver: UnboundedReceiver<Pushed>,
    service: PhantomData<fn() -> S>,
}

impl Endpoint {
    /// Handlers run on the runner; it completes once the endpoint and every
    /// [`Spawner`] from it are dropped. `version` is the embedder's protocol
    /// version: a connection to a side of another one is refused.
    pub(crate) fn new(version: u32) -> (Arc<Self>, Runner) {
        let (spawner, runner) = Runner::new();
        let endpoint = Self {
            subscribers: Mutex::default(),
            calls: Mutex::default(),
            peer: Peer::new(version),
            handlers: Mutex::default(),
            spawner,
        };
        (Arc::new(endpoint), runner)
    }

    /// # Panics
    ///
    /// If a service named `S::NAME` is already registered.
    pub(crate) fn register<S, F, Fut>(&self, handler: F)
    where
        S: Service,
        F: Fn(S::Request) -> Fut + Send + Sync + 'static,
        Fut: Future<Output = anyhow::Result<S::Response>> + Send + 'static,
    {
        self.register_attached::<S, _, _>(move |request, _| handler(request));
    }

    /// [`Endpoint::register`], `handler` handed the attachment each request
    /// arrived over.
    ///
    /// # Panics
    ///
    /// If a service named `S::NAME` is already registered.
    pub(crate) fn register_attached<S, F, Fut>(&self, handler: F)
    where
        S: Service,
        F: Fn(S::Request, Attachment) -> Fut + Send + Sync + 'static,
        Fut: Future<Output = anyhow::Result<S::Response>> + Send + 'static,
    {
        let handler: Handler = Arc::new(move |bytes: Vec<u8>, attachment| {
            match payload::decode::<S::Request>(&bytes) {
                Ok(request) => {
                    let response = handler(request, attachment);
                    async move {
                        let response = response
                            .await
                            .map_err(|error| Fault::Failed(format!("{error:#}")))?;
                        payload::encode(&response)
                            .map_err(|error| Fault::Failed(format!("encode response: {error}")))
                    }
                    .boxed()
                }
                Err(error) => {
                    futures::future::ready(Err(Fault::Failed(format!("decode request: {error}"))))
                        .boxed()
                }
            }
        });
        let mut handlers = self.handlers.lock().unwrap();
        assert!(
            handlers.insert(S::NAME, handler).is_none(),
            "service {} registered twice",
            S::NAME
        );
    }

    pub(crate) fn handle<S: Service>(self: &Arc<Self>) -> Handle<S> {
        Handle {
            endpoint: self.clone(),
            service: PhantomData,
        }
    }

    pub(crate) fn emitter<S: Service>(self: &Arc<Self>) -> Emitter<S> {
        Emitter {
            endpoint: Arc::downgrade(self),
            service: PhantomData,
        }
    }

    pub(crate) fn spawner(&self) -> Spawner {
        self.spawner.clone()
    }

    /// Exchanges envelopes over `connection` until it ends.
    pub(crate) async fn attach(self: &Arc<Self>, connection: Connection) -> Result<(), Error> {
        self.peer
            .attach(
                connection,
                || self.reset(),
                |envelope, attachment| self.receive(envelope, attachment),
            )
            .await
    }

    /// Whether a connection has been attached.
    pub(crate) fn attached_before(&self) -> bool {
        self.peer.attached_before()
    }

    /// Readies the side for a peer started afresh: every request waiting on
    /// the one before fails with [`Error::Restarted`], every [`Events`]
    /// yields it, and nothing else handed to a connection is resent to the
    /// new one. A request never handed to a connection, and not sent within
    /// an epoch, goes to the new one. Requests sent within the epoch before
    /// fail with it unsent, and the answers to requests that arrived within
    /// it are never sent. Called while no connection is attached, or before
    /// one exchanges anything.
    pub(crate) fn reset(&self) {
        self.restart(|peer| Some(peer.reset()));
    }

    /// Drops what is kept for a peer that has left too much of it
    /// unacknowledged, or for too long, as [`Endpoint::reset`] does. The next
    /// connection finds this side one started afresh.
    fn lapse(&self) {
        if self.peer.overdue() {
            self.restart(Peer::lapse);
        }
    }

    /// [`Endpoint::reset`], where `reset` answers the requests kept.
    fn restart(&self, reset: impl FnOnce(&Peer) -> Option<Vec<u64>>) {
        let mut subscribers = self.subscribers.lock().unwrap();
        let waiting = {
            let mut calls = self.calls.lock().unwrap();
            let Some(kept) = reset(&self.peer) else {
                return;
            };
            calls.epoch += 1;
            let mut waiting = std::mem::take(&mut calls.waiting);
            let bound = std::mem::take(&mut calls.bound);
            for id in kept {
                if !bound.contains(&id)
                    && let Some(sender) = waiting.remove(&id)
                {
                    calls.waiting.insert(id, sender);
                }
            }
            waiting
        };
        for (_, sender) in waiting {
            let _ = sender.send(Answer::Restarted);
        }
        for senders in subscribers.values_mut() {
            senders
                .retain(|subscriber| subscriber.sender.unbounded_send(Pushed::Restarted).is_ok());
        }
    }

    /// Ends the side for good: every request waiting and every one made
    /// after fails with [`Error::Closed`], unsent, every [`Events`] ends,
    /// and no request is answered.
    #[cfg(unix)]
    pub(crate) fn close(&self) {
        let mut subscribers = self.subscribers.lock().unwrap();
        let waiting = {
            let mut calls = self.calls.lock().unwrap();
            calls.closed = true;
            self.peer.reset();
            calls.bound.clear();
            std::mem::take(&mut calls.waiting)
        };
        drop(waiting);
        subscribers.clear();
    }

    fn receive(self: &Arc<Self>, envelope: Envelope, attachment: &Attachment) {
        match envelope.kind {
            Kind::Request => self.serve(envelope, attachment),
            Kind::Response { to } => {
                self.answer(&envelope.service, to, Answer::Payload(envelope.payload))
            }
            Kind::Failure { to } => {
                let fault = payload::decode(&envelope.payload)
                    .unwrap_or_else(|error| Fault::Failed(format!("decode failure: {error}")));
                self.answer(&envelope.service, to, Answer::Fault(fault));
            }
            Kind::Event => {
                let mut subscribers = self.subscribers.lock().unwrap();
                if let Some(senders) = subscribers.get_mut(envelope.service.as_str()) {
                    senders.retain(|subscriber| {
                        subscriber.after.is_some()
                            || subscriber
                                .sender
                                .unbounded_send(Pushed::Event(envelope.payload.clone()))
                                .is_ok()
                    });
                }
            }
            Kind::Ack => {}
        }
    }

    /// Runs the request's handler on the runner and sends its answer.
    fn serve(self: &Arc<Self>, envelope: Envelope, attachment: &Attachment) {
        let epoch = {
            let calls = self.calls.lock().unwrap();
            if calls.closed {
                return;
            }
            Epoch(calls.epoch)
        };
        let Envelope {
            id,
            service,
            payload,
            ..
        } = envelope;
        let handler = self.handlers.lock().unwrap().get(service.as_str()).cloned();
        let Some(handler) = handler else {
            self.reply(epoch, &service, id, Err(Fault::NoService));
            return;
        };
        let answer = handler(payload, attachment.clone());
        let endpoint = Arc::downgrade(self);
        self.spawner.spawn(async move {
            let answer = answer.await;
            if let Some(endpoint) = endpoint.upgrade() {
                endpoint.reply(epoch, &service, id, answer);
            }
        });
    }

    /// Sends the answer to request `to`, unless the side was reset or closed
    /// since `epoch`. A response that cannot be sent is answered with a
    /// [`Fault::Failed`] instead.
    fn reply(&self, epoch: Epoch, service: &str, to: u64, answer: Result<Vec<u8>, Fault>) {
        let calls = self.calls.lock().unwrap();
        if calls.closed || Epoch(calls.epoch) != epoch {
            return;
        }
        let fault = match answer {
            Ok(payload) => match self.peer.send(service, Kind::Response { to }, payload) {
                Ok(_) => return,
                Err(error) => Fault::Failed(error.to_string()),
            },
            Err(fault) => fault,
        };
        let bytes = payload::encode(&fault).expect("a fault encodes");
        let _ = self.peer.send(service, Kind::Failure { to }, bytes);
    }

    /// Hands the answer to request `to` of `service` to its caller, and the
    /// events after it to the subscription that waited for it.
    fn answer(&self, service: &str, to: u64, answer: Answer) {
        let mut subscribers = self.subscribers.lock().unwrap();
        if let Some(senders) = subscribers.get_mut(service) {
            for subscriber in senders {
                if subscriber.after == Some(to) {
                    subscriber.after = None;
                }
            }
        }
        let mut calls = self.calls.lock().unwrap();
        calls.bound.remove(&to);
        if let Some(sender) = calls.waiting.remove(&to) {
            let _ = sender.send(answer);
        }
    }
}

impl<S: Service> Handle<S> {
    /// Sends `request` and waits for the answer, across reattached
    /// connections.
    pub async fn request(&self, request: &S::Request) -> Result<S::Response, Error> {
        self.send(request).await
    }

    /// [`Handle::request`], with the request sent at the call rather than
    /// when the answer is first polled. Requests sent from one side reach the
    /// other in the order they were sent.
    pub fn send(
        &self,
        request: &S::Request,
    ) -> impl Future<Output = Result<S::Response, Error>> + Send + use<S> {
        let sent = self.sent(request, None, false);
        async move { Self::answered(sent?.receiver).await }
    }

    /// [`Handle::send`] over the connection of `attachment` alone: written
    /// while it is attached and never resent. Fails with [`Error::Detached`]
    /// when that attachment has ended before an answer arrives, at once where
    /// it already has; the other side may have received the request then, but
    /// not over any later connection.
    pub fn send_over(
        &self,
        request: &S::Request,
        attachment: &Attachment,
    ) -> impl Future<Output = Result<S::Response, Error>> + Send + use<S> {
        let sent = payload::encode(request).and_then(|bytes| {
            let (sender, receiver) = oneshot::channel();
            let mut calls = self.endpoint.calls.lock().unwrap();
            if calls.closed {
                return Err(Error::Closed);
            }
            let id = self
                .endpoint
                .peer
                .send_over(S::NAME, Kind::Request, bytes, attachment)?;
            calls.waiting.insert(id, sender);
            Ok((receiver, id))
        });
        let (endpoint, ended) = (self.endpoint.clone(), attachment.ended());
        async move {
            let (receiver, id) = sent?;
            match futures::future::select(Self::answered(receiver).boxed(), ended.boxed()).await {
                futures::future::Either::Left((answer, _)) => answer,
                futures::future::Either::Right(((), _)) => {
                    endpoint.calls.lock().unwrap().waiting.remove(&id);
                    Err(Error::Detached)
                }
            }
        }
    }

    /// [`Handle::request`], and the events of `S` pushed after its answer
    /// arrived: none pushed before it. Asking for a snapshot this way, the
    /// events continue it with nothing missed and nothing it already holds.
    pub async fn follow(&self, request: &S::Request) -> Result<(S::Response, Events<S>), Error> {
        let (sender, receiver) = mpsc::unbounded();
        let sent = {
            let mut subscribers = self.endpoint.subscribers.lock().unwrap();
            let sent = self.sent(request, None, false)?;
            subscribers.entry(S::NAME).or_default().push(Subscriber {
                sender,
                after: Some(sent.id),
            });
            sent
        };
        let events = Events {
            receiver,
            service: PhantomData,
        };
        Ok((Self::answered(sent.receiver).await?, events))
    }

    /// [`Handle::request`], answering the epoch it was sent in. With
    /// `within`, fails with [`Error::Restarted`], sending nothing, unless
    /// that epoch is still the current one.
    pub(crate) async fn request_within(
        &self,
        request: &S::Request,
        within: Option<Epoch>,
    ) -> Result<(S::Response, Epoch), Error> {
        let sent = self.sent(request, within, true)?;
        Ok((Self::answered(sent.receiver).await?, sent.epoch))
    }

    /// Sends `request`, waiting for its answer. With `within`, fails with
    /// [`Error::Restarted`] unless that epoch is the current one; a request
    /// sent `bound` belongs to its epoch.
    fn sent(
        &self,
        request: &S::Request,
        within: Option<Epoch>,
        bound: bool,
    ) -> Result<Sent, Error> {
        let bytes = payload::encode(request)?;
        let (sender, receiver) = oneshot::channel();
        let mut calls = self.endpoint.calls.lock().unwrap();
        if calls.closed {
            return Err(Error::Closed);
        }
        let epoch = Epoch(calls.epoch);
        if within.is_some_and(|within| within != epoch) {
            return Err(Error::Restarted);
        }
        let id = self.endpoint.peer.send(S::NAME, Kind::Request, bytes)?;
        calls.waiting.insert(id, sender);
        if bound {
            calls.bound.insert(id);
        }
        Ok(Sent {
            receiver,
            epoch,
            id,
        })
    }

    async fn answered(receiver: oneshot::Receiver<Answer>) -> Result<S::Response, Error> {
        match receiver.await.map_err(|_| Error::Closed)? {
            Answer::Payload(bytes) => payload::decode(&bytes),
            Answer::Fault(Fault::NoService) => Err(Error::NoService(S::NAME.to_owned())),
            Answer::Fault(Fault::Failed(message)) => Err(Error::Remote {
                service: S::NAME.to_owned(),
                message,
            }),
            Answer::Restarted => Err(Error::Restarted),
        }
    }

    pub fn events(&self) -> Events<S> {
        let (sender, receiver) = mpsc::unbounded();
        let mut subscribers = self.endpoint.subscribers.lock().unwrap();
        if !self.endpoint.calls.lock().unwrap().closed {
            subscribers.entry(S::NAME).or_default().push(Subscriber {
                sender,
                after: None,
            });
        }
        drop(subscribers);
        Events {
            receiver,
            service: PhantomData,
        }
    }
}

impl<S> Clone for Handle<S> {
    fn clone(&self) -> Self {
        Self {
            endpoint: self.endpoint.clone(),
            service: PhantomData,
        }
    }
}

impl<S: Service> Emitter<S> {
    /// Queues `event` for the other side, written now if a connection is
    /// attached and resent like any envelope. Envelopes reach the other side
    /// in the order they were queued: an event emitted while a request's
    /// handler runs reaches it before that request's answer.
    ///
    /// Events not acknowledged are kept up to 16 MiB of them, or for ten
    /// minutes, while no connection is attached or the one attached is
    /// silent. Past that they are dropped, and the other side finds this one
    /// started afresh when it attaches: its [`Events`] yield
    /// [`Error::Restarted`].
    pub fn emit(&self, event: &S::Event) -> Result<(), Error> {
        let endpoint = self.endpoint.upgrade().ok_or(Error::Closed)?;
        let bytes = payload::encode(event)?;
        endpoint.lapse();
        endpoint.peer.send(S::NAME, Kind::Event, bytes)?;
        Ok(())
    }
}

impl<S> Clone for Emitter<S> {
    fn clone(&self) -> Self {
        Self {
            endpoint: self.endpoint.clone(),
            service: PhantomData,
        }
    }
}

impl<S: Service> Stream for Events<S> {
    type Item = Result<S::Event, Error>;

    fn poll_next(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Option<Self::Item>> {
        self.receiver.poll_next_unpin(cx).map(|pushed| {
            pushed.map(|pushed| match pushed {
                Pushed::Event(bytes) => payload::decode(&bytes),
                Pushed::Restarted => Err(Error::Restarted),
            })
        })
    }
}

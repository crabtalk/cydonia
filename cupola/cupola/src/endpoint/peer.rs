//! One side's envelope bookkeeping, shared by the client and the server:
//! ids, acknowledgement, the resend buffer and the attached connection.

use std::{
    collections::VecDeque,
    hash::{BuildHasher as _, RandomState},
    pin::pin,
    sync::{Mutex, MutexGuard},
    time::{Duration, Instant},
};

use futures::{
    StreamExt,
    channel::mpsc::{self, UnboundedSender},
    future::{Either, select},
};

use crate::{
    Attachment, Connection, Error,
    wire::{Envelope, Hello, Kind},
};

/// The most bytes of events kept for a peer that is not there.
const KEPT: usize = 16 << 20;
/// How long events are kept for a peer that acknowledges none of them.
const ABSENT: Duration = Duration::from_secs(10 * 60);
/// How long a peer attached may leave [`KEPT`] events unacknowledged.
const STALLED: Duration = Duration::from_secs(30);

pub(crate) struct Peer {
    /// The embedder's protocol version, exchanged in a [`Hello`] at the
    /// start of every connection.
    version: u32,
    state: Mutex<State>,
}

struct State {
    /// This side's instance, exchanged in the [`Hello`] too. Another is drawn
    /// when [`Peer::lapse`] drops what was kept.
    instance: u64,
    /// The id of the last envelope sent.
    sent: u64,
    /// The highest id received from the peer.
    received: u64,
    /// Sent and not acknowledged, in id order, each with whether it was
    /// handed to a connection.
    unacked: VecDeque<(Envelope, bool)>,
    /// The bytes of the events in `unacked`.
    events: usize,
    /// Since when `unacked` has held something with nothing heard from the
    /// peer; `None` while it is empty.
    unheard: Option<Instant>,
    /// What was kept has been dropped and no connection attached since:
    /// events are dropped as they are sent.
    lapsed: bool,
    /// The instance of the peer last attached.
    theirs: Option<u64>,
    generation: u64,
    live: Option<Live>,
}

struct Live {
    generation: u64,
    outgoing: UnboundedSender<Outgoing>,
}

enum Outgoing {
    Envelope(Envelope),
    /// Acknowledge what has been received, unless a later write already has.
    Ack,
}

impl State {
    fn new() -> Self {
        Self {
            instance: instance(),
            sent: 0,
            received: 0,
            unacked: VecDeque::new(),
            events: 0,
            unheard: None,
            lapsed: false,
            theirs: None,
            generation: 0,
            live: None,
        }
    }

    /// Whether the peer has left events unacknowledged past what is kept.
    fn overdue(&self) -> bool {
        let Some(unheard) = self.unheard.filter(|_| self.events > 0) else {
            return false;
        };
        let silent = unheard.elapsed();
        silent > ABSENT || (self.events > KEPT && (self.live.is_none() || silent > STALLED))
    }

    /// [`Peer::reset`].
    fn reset(&mut self) -> Vec<u64> {
        self.received = 0;
        self.events = 0;
        self.unacked
            .retain(|(envelope, written)| !written && envelope.kind == Kind::Request);
        self.unheard = (!self.unacked.is_empty()).then(Instant::now);
        self.unacked
            .iter()
            .map(|(envelope, _)| envelope.id)
            .collect()
    }
}

fn instance() -> u64 {
    RandomState::new().hash_one(std::process::id())
}

/// The bytes `envelope` counts for among the events kept.
fn weight(envelope: &Envelope) -> usize {
    match envelope.kind {
        Kind::Event => envelope.payload.len(),
        _ => 0,
    }
}

impl Peer {
    pub(crate) fn new(version: u32) -> Self {
        Self {
            version,
            state: Mutex::new(State::new()),
        }
    }

    /// Whether a connection has been attached.
    pub(crate) fn attached_before(&self) -> bool {
        self.state().generation > 0
    }

    fn state(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap()
    }

    /// Queues an envelope and returns its id. It is written now if a
    /// connection is attached, and again on every attach until acknowledged.
    /// One that could encode over [`MAX_FRAME`](crate::wire::MAX_FRAME) is
    /// refused and never queued. An event sent once what was kept has lapsed
    /// is dropped, until a connection attaches.
    pub(crate) fn send(&self, service: &str, kind: Kind, payload: Vec<u8>) -> Result<u64, Error> {
        Envelope::fits(service, &payload)?;
        let mut state = self.state();
        if state.lapsed && kind == Kind::Event {
            return Ok(state.sent);
        }
        state.sent += 1;
        let envelope = Envelope {
            id: state.sent,
            ack_id: 0,
            service: service.to_owned(),
            kind,
            payload,
        };
        let written = match &state.live {
            Some(live) => live
                .outgoing
                .unbounded_send(Outgoing::Envelope(envelope.clone()))
                .is_ok(),
            None => false,
        };
        state.events += weight(&envelope);
        state.unheard.get_or_insert_with(Instant::now);
        state.unacked.push_back((envelope, written));
        Ok(state.sent)
    }

    /// Writes an envelope over the connection `attachment` is of and returns
    /// its id, never keeping it to resend. Refused with [`Error::Detached`]
    /// unless that connection is the one attached.
    pub(crate) fn send_over(
        &self,
        service: &str,
        kind: Kind,
        payload: Vec<u8>,
        attachment: &Attachment,
    ) -> Result<u64, Error> {
        Envelope::fits(service, &payload)?;
        let mut state = self.state();
        let live = state
            .live
            .as_ref()
            .filter(|live| live.generation == attachment.generation)
            .map(|live| live.outgoing.clone())
            .ok_or(Error::Detached)?;
        state.sent += 1;
        let envelope = Envelope {
            id: state.sent,
            ack_id: 0,
            service: service.to_owned(),
            kind,
            payload,
        };
        let _ = live.unbounded_send(Outgoing::Envelope(envelope));
        Ok(state.sent)
    }

    /// Forgets what was received and drops what was not acknowledged, for a
    /// peer that starts afresh, but for the requests never handed to a
    /// connection, which go to it: answers their ids. Ids sent go on
    /// increasing. Called while no connection is attached, or before one
    /// exchanges anything.
    pub(crate) fn reset(&self) -> Vec<u64> {
        self.state().reset()
    }

    /// Whether [`Peer::lapse`] would drop what is kept.
    pub(crate) fn overdue(&self) -> bool {
        self.state().overdue()
    }

    /// Where the peer has left events unacknowledged past what is kept, drops
    /// them as [`Peer::reset`] does, lets go of the connection attached, and
    /// makes this side one started afresh to the peer's next attachment.
    pub(crate) fn lapse(&self) -> Option<Vec<u64>> {
        let mut state = self.state();
        if !state.overdue() {
            return None;
        }
        state.instance = instance();
        state.lapsed = true;
        state.live = None;
        Some(state.reset())
    }

    /// Exchanges [`Hello`]s over `connection`, then runs it until either
    /// stream ends or fails, handing every envelope not seen before to
    /// `receive` with this connection's [`Attachment`]. A peer of another
    /// version fails the attachment with [`Error::Version`] before anything
    /// it sent is read past its version. A peer of another instance than the
    /// one attached before is one started afresh: `replaced` runs before
    /// anything is exchanged with it. Attaching while another connection is
    /// attached stops writing to the earlier one once the hellos agree.
    pub(crate) async fn attach(
        &self,
        connection: Connection,
        replaced: impl FnOnce(),
        receive: impl Fn(Envelope, &Attachment),
    ) -> Result<(), Error> {
        let Connection {
            mut reader,
            mut writer,
        } = connection;
        let instance = self.state().instance;
        Hello {
            version: self.version,
            instance,
        }
        .write(&mut writer)
        .await?;
        let Some(hello) = Hello::read(&mut reader, self.version).await? else {
            return Ok(());
        };
        let before = self.state().theirs.replace(hello.instance);
        if before.is_some_and(|before| before != hello.instance) {
            replaced();
        }
        let (outgoing, mut queue) = mpsc::unbounded();
        let generation = {
            let mut state = self.state();
            // Lapsed since the hello: the peer was told of the instance before.
            if state.instance != instance {
                return Ok(());
            }
            state.lapsed = false;
            state.unheard = (!state.unacked.is_empty()).then(Instant::now);
            state.generation += 1;
            let _ = outgoing.unbounded_send(Outgoing::Ack);
            for (envelope, written) in &mut state.unacked {
                *written = true;
                let _ = outgoing.unbounded_send(Outgoing::Envelope(envelope.clone()));
            }
            state.live = Some(Live {
                generation: state.generation,
                outgoing,
            });
            state.generation
        };
        let (_live, attachment) = Attachment::start(generation);

        let write = async {
            let mut acked = 0;
            while let Some(outgoing) = queue.next().await {
                let received = self.state().received;
                let mut envelope = match outgoing {
                    Outgoing::Envelope(envelope) => envelope,
                    Outgoing::Ack if received > acked => Envelope::ack(),
                    Outgoing::Ack => continue,
                };
                envelope.ack_id = received;
                acked = received;
                envelope.write(&mut writer).await?;
            }
            Ok(())
        };
        let read = async {
            while let Some(envelope) = Envelope::read(&mut reader).await? {
                if self.accept(&envelope) {
                    receive(envelope, &attachment);
                }
            }
            Ok(())
        };
        let result = match select(pin!(read), pin!(write)).await {
            Either::Left((result, _)) | Either::Right((result, _)) => result,
        };

        let mut state = self.state();
        if state
            .live
            .as_ref()
            .is_some_and(|live| live.generation == generation)
        {
            state.live = None;
        }
        result
    }

    /// Drops what `envelope` acknowledges from the resend buffer, and answers
    /// whether it is new.
    fn accept(&self, envelope: &Envelope) -> bool {
        let mut state = self.state();
        while state
            .unacked
            .front()
            .is_some_and(|(sent, _)| sent.id <= envelope.ack_id)
        {
            if let Some((envelope, _)) = state.unacked.pop_front() {
                state.events -= weight(&envelope);
            }
        }
        state.unheard = (!state.unacked.is_empty()).then(Instant::now);
        if envelope.kind == Kind::Ack || envelope.id <= state.received {
            return false;
        }
        state.received = envelope.id;
        if let Some(live) = &state.live {
            let _ = live.outgoing.unbounded_send(Outgoing::Ack);
        }
        true
    }
}

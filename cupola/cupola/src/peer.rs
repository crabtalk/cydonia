//! One side's envelope bookkeeping, shared by the client and the server:
//! ids, acknowledgement, the resend buffer and the attached connection.

use std::{
    collections::VecDeque,
    hash::{BuildHasher as _, RandomState},
    pin::pin,
    sync::{Mutex, MutexGuard},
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

pub(crate) struct Peer {
    /// The embedder's protocol version, exchanged in a [`Hello`] at the
    /// start of every connection.
    version: u32,
    /// This side's instance, exchanged in the [`Hello`] too.
    instance: u64,
    state: Mutex<State>,
}

#[derive(Default)]
struct State {
    /// The id of the last envelope sent.
    sent: u64,
    /// The highest id received from the peer.
    received: u64,
    /// Sent and not acknowledged, in id order, each with whether it was
    /// handed to a connection.
    unacked: VecDeque<(Envelope, bool)>,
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

impl Peer {
    pub(crate) fn new(version: u32) -> Self {
        Self {
            version,
            instance: RandomState::new().hash_one(std::process::id()),
            state: Mutex::new(State::default()),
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
    /// refused and never queued.
    pub(crate) fn send(&self, service: &str, kind: Kind, payload: Vec<u8>) -> Result<u64, Error> {
        Envelope::fits(service, &payload)?;
        let mut state = self.state();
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
        let mut state = self.state();
        state.received = 0;
        state
            .unacked
            .retain(|(envelope, written)| !written && envelope.kind == Kind::Request);
        state
            .unacked
            .iter()
            .map(|(envelope, _)| envelope.id)
            .collect()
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
        Hello {
            version: self.version,
            instance: self.instance,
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
            state.unacked.pop_front();
        }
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

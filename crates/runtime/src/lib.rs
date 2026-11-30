//! Cydonia without a window: the sessions on this machine and the agents they
//! run. Nothing here reaches for gpui.

use preferences::OfferCache;
use session::Event;
use sessions::{Held, Pump};
use std::collections::BTreeMap;

pub mod agent;
pub mod attachment;
pub mod config;
pub mod identity;
pub mod preferences;
pub mod session;
pub mod sessions;

/// Everything this machine's Cydonia holds while it runs.
pub struct Runtime {
    /// What each agent last offered, per project.
    pub offers: OfferCache,
    sessions: BTreeMap<u64, Held>,
    /// The id the next session is given. Ids mean nothing across a launch.
    next: u64,
    outbox: Vec<Out>,
}

/// What the runtime hands the host to carry out, in the order it was made.
pub enum Out {
    /// A change to a session, for whoever shows it.
    Event(u64, Event),
    /// An agent process starting for a session, for the host to drive. It
    /// replaces any the session had.
    Pump(u64, Pump),
    /// Stop driving the session's agent process.
    Stop(u64),
}

impl Runtime {
    /// The runtime as this machine's files leave it.
    pub fn load() -> Self {
        Self {
            offers: OfferCache::load(),
            sessions: BTreeMap::new(),
            next: 1,
            outbox: Vec::new(),
        }
    }

    /// What the host is to carry out, taken.
    pub fn take(&mut self) -> Vec<Out> {
        std::mem::take(&mut self.outbox)
    }
}

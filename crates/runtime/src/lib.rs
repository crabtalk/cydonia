//! Cydonia without a window: the sessions on this machine and the agents they
//! run. Nothing here reaches for gpui. It answers `cydonia-protocol`'s
//! services; what else is public is for the host that embeds it.

use preferences::OfferCache;
use protocol::session::Change;
use sessions::{Held, Input};
use std::{collections::BTreeMap, sync::Arc};
use tokio::sync::{
    Notify,
    mpsc::{UnboundedReceiver, UnboundedSender, unbounded_channel},
};
use writer::Writer;

pub mod agent;
pub mod attachment;
pub mod config;
pub mod identity;
pub mod preferences;
pub mod sessions;
mod writer;

/// Everything this machine's Cydonia holds while it runs. One owner calls it,
/// one call at a time.
pub struct Runtime {
    /// What each agent last offered, per project.
    pub offers: OfferCache,
    sessions: BTreeMap<u64, Held>,
    /// The id the next session is given. Ids mean nothing across a launch.
    next: u64,
    outbox: Vec<Change>,
    inbox: UnboundedReceiver<Input>,
    sender: UnboundedSender<Input>,
    wake: Arc<Notify>,
    writer: Writer,
}

impl Runtime {
    /// The runtime as this machine's files leave it.
    pub fn load() -> Self {
        let (sender, inbox) = unbounded_channel();
        Self {
            offers: OfferCache::load(),
            sessions: BTreeMap::new(),
            next: 1,
            outbox: Vec::new(),
            inbox,
            sender,
            wake: Arc::new(Notify::new()),
            writer: Writer::start(),
        }
    }

    /// The changes made since the last take, in the order they were made.
    pub fn take(&mut self) -> Vec<Change> {
        std::mem::take(&mut self.outbox)
    }

    /// Notified when something waits for [`Self::poll`]. A notification that
    /// lands while nobody waits is kept for the next wait.
    pub fn waker(&self) -> Arc<Notify> {
        self.wake.clone()
    }

    /// Block until every write asked for so far is on disk.
    pub fn settle_writes(&self) {
        self.writer.settle();
    }
}

//! Cydonia without a window: the projects open on this machine, the sessions
//! in them and the agents they run. Nothing here reaches for gpui. It answers
//! `cydonia-protocol`'s services, calls the window services of the
//! controllers attached to it through [`windows::Windows`], and answers the
//! MCP tools ([`tools`]); what else is public is for the host that embeds it.

use mcp::rail;
use preferences::OfferCache;
use projects::Open;
use protocol::{project, session::Change};
use sessions::{Held, Input};
use settings::Mcp;
use std::{collections::BTreeMap, sync::Arc};
use tokio::sync::{
    Notify,
    mpsc::{UnboundedReceiver, UnboundedSender, unbounded_channel},
};
use tools::Offered;
use windows::Windows;
use writer::Writer;

pub mod agent;
pub mod attachment;
pub mod config;
pub mod identity;
pub mod preferences;
pub mod projects;
pub mod sessions;
pub mod settings;
mod terminals;
pub mod tools;
pub mod windows;
mod writer;

/// What the runtime's calls changed since the last take, per service, each in
/// the order it was made.
#[derive(Default)]
pub struct Outbox {
    pub sessions: Vec<Change>,
    pub projects: Vec<project::Event>,
}

/// Everything this machine's Cydonia holds while it runs. One owner calls it,
/// one call at a time.
pub struct Runtime {
    /// What each agent last offered, per project.
    pub offers: OfferCache,
    /// The open projects, in the order they were opened.
    projects: Vec<Open>,
    sessions: BTreeMap<u64, Held>,
    /// The id the next session is given. Ids mean nothing across a launch.
    next: u64,
    outbox: Outbox,
    inbox: UnboundedReceiver<Input>,
    sender: UnboundedSender<Input>,
    wake: Arc<Notify>,
    writer: Writer,
    /// The controllers attached, and the window services each serves.
    pub windows: Windows,
    offered: Offered,
    /// What the MCP tools asked that changes the runtime.
    asks: UnboundedReceiver<rail::Request>,
    asked: UnboundedSender<rail::Request>,
    mcp: Mcp,
    /// Whether `[features]` lets the tools be served, and the browser tools
    /// be offered.
    gates: (bool, bool),
}

impl Runtime {
    /// The runtime as this machine's files leave it.
    pub fn load() -> Self {
        let (sender, inbox) = unbounded_channel();
        let (asked, asks) = unbounded_channel();
        let file = settings::File::read();
        Self {
            offers: OfferCache::load(),
            projects: Vec::new(),
            sessions: BTreeMap::new(),
            next: 1,
            outbox: Outbox::default(),
            inbox,
            sender,
            wake: Arc::new(Notify::new()),
            writer: Writer::start(),
            windows: Windows::default(),
            offered: Offered::default(),
            asks,
            asked,
            mcp: file.mcp(),
            gates: file.gates(),
        }
    }

    /// The changes made since the last take, in the order they were made.
    pub fn take(&mut self) -> Outbox {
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

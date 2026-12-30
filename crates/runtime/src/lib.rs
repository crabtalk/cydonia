//! Cydonia without a window: the projects open on this machine, the sessions
//! in them and the agents they run, their articles, tables, boards, canvases
//! designs and films, and what their directories hold beyond `.cydonia/`. Nothing here
//! reaches for gpui. It answers
//! `cydonia-protocol`'s services, calls the window services of the
//! controllers attached to it through [`windows::Windows`], and answers the
//! MCP tools ([`tools`]); what else is public is for the host that embeds it.

use articles::Articles;
use boards::Boards;
use canvases::Canvases;
use designs::Designs;
use files::Files;
use films::Films;
use gateway::Gateway;
use identity::{Shelf, Store as _};
use mcp::rail;
use preferences::OfferCache;
use projects::Open;
use protocol::{
    agent::Roster, app, article, board, canvas, design, file, film, project, session::Change, table,
};
use sessions::{Held, Input};
use settings::{Gates, Mcp};
use shelves::disk::Disk;
use std::{
    collections::BTreeMap,
    path::PathBuf,
    sync::{Arc, Mutex, MutexGuard, PoisonError},
};
use tables::Tables;
use tokio::sync::{
    Notify,
    mpsc::{UnboundedReceiver, UnboundedSender, unbounded_channel},
};
use tools::Offered;
use watch::Watches;
use windows::Windows;
use worker::{Answers, Worker};

pub mod agent;
pub mod agents;
pub mod answer;
mod apps;
pub mod articles;
pub mod attachment;
pub mod boards;
pub mod canvases;
pub mod config;
pub mod designs;
mod files;
pub mod films;
pub mod gateway;
pub mod git;
pub mod identity;
pub mod preferences;
pub mod projects;
mod search;
pub mod sessions;
pub mod settings;
mod shelves;
pub mod tables;
mod team;
mod terminals;
#[cfg(feature = "test-support")]
pub mod testing;
pub mod tools;
pub mod usage;
pub mod watch;
pub mod welcome;
pub mod windows;
mod worker;

/// What the runtime's calls changed since the last take, per service, each in
/// the order it was made.
#[derive(Default)]
pub struct Outbox {
    pub sessions: Vec<Change>,
    /// The agents kept, their programs and their teams, where any changed.
    pub agents: Option<Roster>,
    pub projects: Vec<project::Event>,
    pub tables: Vec<table::Event>,
    pub articles: Vec<article::Event>,
    pub boards: Vec<board::Event>,
    pub files: Vec<file::Event>,
    pub apps: Vec<app::Event>,
    pub canvases: Vec<canvas::Event>,
    pub designs: Vec<design::Event>,
    pub films: Vec<film::Event>,
}

/// Everything this machine's Cydonia holds while it runs. One owner calls it,
/// one call at a time.
pub struct Runtime {
    /// What each agent last offered, per project.
    pub offers: OfferCache,
    /// The open projects, in the order they were opened.
    projects: Vec<Open>,
    sessions: BTreeMap<u64, Held>,
    /// Shared with the hand the MCP tools reach them through.
    articles: Arc<Mutex<Articles>>,
    /// Shared with the hand the MCP tools reach them through.
    boards: Arc<Mutex<Boards>>,
    /// Shared with the hand the MCP tools reach them through.
    canvases: Arc<Mutex<Canvases>>,
    /// Shared with the hand the MCP tools reach them through.
    designs: Arc<Mutex<Designs>>,
    /// Shared with the hand the MCP tools reach them through.
    films: Arc<Mutex<Films>>,
    /// The id the next session is given. Ids mean nothing across a launch.
    next: u64,
    outbox: Outbox,
    inbox: UnboundedReceiver<Input>,
    sender: UnboundedSender<Input>,
    wake: Arc<Notify>,
    writer: Worker,
    /// Shared with the hand the MCP tools reach them through.
    tables: Tables,
    /// What the calls on the tables made.
    paged: Answers<table::Event>,
    /// What the `projects` calls answered off the runtime's thread.
    answered: Answers<project::Event>,
    /// The welcome projects the writer wrote, to open; `None` for one it
    /// could not write.
    welcomed: Answers<Option<PathBuf>>,
    /// What the user's MCP servers answered their pages.
    paged_apps: Answers<app::Event>,
    /// The gateway's count of listings the window was last told of.
    apps_listed: u64,
    /// Runs searches and usage reads.
    lookups: Worker,
    /// The files thread and the directories watched.
    files: Files,
    /// The watches on the open projects' `.cydonia/`.
    watches: Watches,
    /// The controllers attached, and the window services each serves.
    pub windows: Windows,
    offered: Offered,
    /// The agent identities and teams kept, and the agents `settings.toml`
    /// lists, as last read or written.
    roster: Roster,
    /// What the MCP tools asked that changes the runtime.
    asks: UnboundedReceiver<rail::Request>,
    asked: UnboundedSender<rail::Request>,
    mcp: Mcp,
    gates: Gates,
}

impl Runtime {
    /// The runtime as this machine's files leave it.
    pub fn load() -> Self {
        let (sender, inbox) = unbounded_channel();
        let (asked, asks) = unbounded_channel();
        let file = settings::File::read();
        let wake = Arc::new(Notify::new());
        let writer = Worker::start("cydonia-writer");
        let files = Files::start(wake.clone());
        let watches = Watches::start(file.watch_bounce(), wake.clone());
        let (paged, answered, welcomed, paged_apps) = (
            Answers::new(wake.clone()),
            Answers::new(wake.clone()),
            Answers::new(wake.clone()),
            Answers::new(wake.clone()),
        );
        Gateway::get().show_in(sender.clone(), wake.clone());
        Self {
            offers: OfferCache::load(),
            projects: Vec::new(),
            sessions: BTreeMap::new(),
            articles: Arc::new(Mutex::new(Articles::new(
                Disk::new(writer.clone(), wake.clone()),
                wake.clone(),
            ))),
            boards: Arc::new(Mutex::new(Boards::new(Disk::new(
                writer.clone(),
                wake.clone(),
            )))),
            canvases: Arc::new(Mutex::new(Canvases::new(Disk::new(
                writer.clone(),
                wake.clone(),
            )))),
            designs: Arc::new(Mutex::new(Designs::new(Disk::new(
                writer.clone(),
                wake.clone(),
            )))),
            films: Arc::new(Mutex::new(Films::new(Disk::new(
                writer.clone(),
                wake.clone(),
            )))),
            next: 1,
            outbox: Outbox::default(),
            inbox,
            sender,
            wake,
            writer,
            tables: Tables::start(&paged),
            paged,
            answered,
            welcomed,
            paged_apps,
            apps_listed: Gateway::get().listed(),
            lookups: Worker::start("cydonia-lookups"),
            files,
            watches,
            windows: Windows::default(),
            offered: Offered::default(),
            roster: Roster {
                identities: Shelf::all(),
                programs: Vec::new(),
                teams: team::File::read().teams,
            },
            asks,
            asked,
            mcp: file.mcp(),
            gates: file.gates(),
        }
    }

    /// The changes made since the last take, in the order they were made.
    pub fn take(&mut self) -> Outbox {
        let articles = self.articles().take_events();
        self.outbox.articles.extend(articles);
        let boards = self.boards().take_events();
        self.outbox.boards.extend(boards);
        let canvases = self.canvases().take_events();
        self.outbox.canvases.extend(canvases);
        let designs = self.designs().take_events();
        self.outbox.designs.extend(designs);
        let films = self.films().take_events();
        self.outbox.films.extend(films);
        self.outbox.tables.extend(self.paged.take());
        std::mem::take(&mut self.outbox)
    }

    /// The articles, and the calls on them: `protocol::articles`. Never held
    /// across a call on the MCP tools.
    pub fn articles(&self) -> MutexGuard<'_, Articles> {
        let mut articles = self.articles.lock().unwrap_or_else(PoisonError::into_inner);
        articles.land();
        articles
    }

    /// The boards, and the calls on them: `protocol::boards`. Never held
    /// across a call on the MCP tools.
    pub fn boards(&self) -> MutexGuard<'_, Boards> {
        let mut boards = self.boards.lock().unwrap_or_else(PoisonError::into_inner);
        boards.land();
        boards
    }

    /// The canvases, and the calls on them: `protocol::canvases`. Never held
    /// across a call on the MCP tools.
    pub fn canvases(&self) -> MutexGuard<'_, Canvases> {
        let mut canvases = self.canvases.lock().unwrap_or_else(PoisonError::into_inner);
        canvases.land();
        canvases
    }

    /// The designs, and the calls on them: `protocol::designs`. Never held
    /// across a call on the MCP tools.
    pub fn designs(&self) -> MutexGuard<'_, Designs> {
        let mut designs = self.designs.lock().unwrap_or_else(PoisonError::into_inner);
        designs.land();
        designs
    }

    /// The films, and the calls on them: `protocol::films`. Never held across
    /// a call on the MCP tools.
    pub fn films(&self) -> MutexGuard<'_, Films> {
        let mut films = self.films.lock().unwrap_or_else(PoisonError::into_inner);
        films.land();
        films
    }

    /// Notified when something waits for [`Self::poll`]. A notification that
    /// lands while nobody waits is kept for the next wait.
    pub fn waker(&self) -> Arc<Notify> {
        self.wake.clone()
    }

    /// Block until every write asked for so far, and every article's edits,
    /// are on disk.
    pub fn settle_writes(&self) {
        self.articles().write_all();
        self.writer.settle();
    }
}

//! What the tools ask of the runtime that serves them: the projects it holds
//! open, the agents it offers, the sessions it runs, the tables of its
//! projects, and what only a window can do, which the runtime asks of a
//! window.
//!
//! One hand, installed by the runtime. A build with nothing installed — the
//! tests, a caller that mounted the tool sets on their own — refuses rather
//! than pretends.
//!
//! Every call here blocks the calling thread until the hand answers. Never
//! call one from the thread the runtime is called on.
//!
//! The articles, boards, canvases, designs and films are each reached through a hand
//! of their own — [`articles`], [`boards`], [`canvases`], [`designs`], [`films`] — which
//! runs a tool's work on the calling thread with the runtime's entries of that
//! kind held. An agent's change to an article's markdown is a request of its
//! own ([`Request::Article`]): the window holding the article open makes it.
//! A search across a project's entries runs on the calling thread too, through
//! [`search`].

use crate::tool::{Answer, Trouble};
use artifact::{
    board::View,
    kind::Kind,
    search::{Match, Query},
    session::{mode::Mode, number::Number},
};
use protocol::{
    article, articles, boards, canvases, designs, films,
    session::{Settled, Started},
    tables,
    window::{Act, Artboard, Page, Shown},
};
use std::{
    path::{Path, PathBuf},
    sync::{RwLock, mpsc},
    time::Duration,
};

/// What the runtime does about a request.
static HAND: RwLock<Option<Hand>> = RwLock::new(None);

/// What runs a tool's work on the runtime's articles.
static ARTICLES: RwLock<Option<Shelf<dyn articles::Handler>>> = RwLock::new(None);

/// What runs a tool's work on the runtime's boards.
static BOARDS: RwLock<Option<Shelf<dyn boards::Handler>>> = RwLock::new(None);

/// What runs a tool's work on the runtime's canvases.
static CANVASES: RwLock<Option<Shelf<dyn canvases::Handler>>> = RwLock::new(None);

/// What runs a tool's work on the runtime's designs.
static DESIGNS: RwLock<Option<Shelf<dyn designs::Handler>>> = RwLock::new(None);

/// What runs a tool's work on the runtime's films.
static FILMS: RwLock<Option<Shelf<dyn films::Handler>>> = RwLock::new(None);

/// What runs a tool's search on the runtime's entries.
static SEARCH: RwLock<Option<Search>> = RwLock::new(None);

/// What moves an article for a tool.
static MOVE: RwLock<Option<Move>> = RwLock::new(None);

/// What sets an article's cover for a tool.
static COVER: RwLock<Option<SetCover>> = RwLock::new(None);

/// How long a call for a page or a film's frames waits for the window's answer.
const BROWSE_TIMEOUT: Duration = Duration::from_secs(45);

const START_TIMEOUT: Duration = Duration::from_secs(10);

/// How long a send waits for the runtime to take it.
const SEND_TIMEOUT: Duration = Duration::from_secs(10);

/// How long a read of what the runtime or the window holds waits.
const READ_TIMEOUT: Duration = Duration::from_secs(5);

/// How long a look at the MCP servers waits, each being connected to.
const SERVERS_TIMEOUT: Duration = Duration::from_secs(30);

/// How long an agent's change to an article waits for the window's answer.
const ARTICLE_TIMEOUT: Duration = Duration::from_secs(10);

/// How long a table call waits for the runtime's answer.
const TABLE_TIMEOUT: Duration = Duration::from_secs(60);

/// What a tool asks the runtime to change. Closing takes a project off it and
/// stops the agents running in it; nothing on disk is touched either way.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Change {
    Open(PathBuf),
    Close(PathBuf),
    /// A new title for the session filed under `session`: in the user's slot
    /// where the user named it, else in the agent's.
    Rename {
        session: String,
        title: String,
    },
    /// The labels the session filed under `session` carries, replacing what
    /// it had. Normalised.
    Label {
        session: String,
        labels: Vec<String>,
    },
    /// Cancel the turn in flight in the session filed under `session`.
    Cancel {
        session: String,
    },
}

pub enum Request {
    Change(Change),
    Send(Delivery),
    Start(Start),
    Wait(Wait),
    Address(Address),
    Browse(Browse),
    Frames(Frames),
    Tables(TableCall),
    Article(ArticleWrite),
    Servers(ServersCall),
    Suggest(Suggestion),
    /// The projects open, in the order they were opened.
    Open(mpsc::Sender<Vec<PathBuf>>),
    /// The agents offered for session creation.
    Agents(mpsc::Sender<Vec<Agent>>),
    /// How a new board is laid out.
    BoardView(mpsc::Sender<View>),
    /// The entries a window has on screen.
    Shown(mpsc::Sender<Result<Vec<Shown>, String>>),
}

/// A new session in the project at `project` on `agent` — an identity's id, or
/// an agent's registry id or name — seeded with `message`. Answered once it is
/// filed, or for a terminal run once a window has started it; or refused.
pub struct Start {
    pub project: PathBuf,
    pub agent: String,
    pub message: String,
    pub reply: mpsc::Sender<Result<Started, String>>,
}

/// Which agent identity `handle` names in the open project at `project`, and
/// its current session there; or refused.
pub struct Address {
    pub project: PathBuf,
    pub handle: String,
    pub reply: mpsc::Sender<Result<Addressed, String>>,
}

/// The agent identity an [`Address`] names.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Addressed {
    pub id: String,
    pub name: String,
    /// Its current session's record id and number, once that is on disk.
    pub session: Option<(String, Number)>,
}

/// A prompt for the session filed under `session` — its record id, which is
/// unique across projects — answered once it is sent, or refused.
pub struct Delivery {
    pub session: String,
    pub message: String,
    pub reply: mpsc::Sender<Result<(), String>>,
}

/// A wait on the session filed under `session`, answered once it is settled:
/// no turn in flight and no prompt queued, or its agent gone. Answered at once
/// when it already is, refused when the session is not open. A session closed
/// before then drops `reply`.
pub struct Wait {
    pub session: String,
    pub reply: mpsc::Sender<Result<Settled, String>>,
}

/// A named agent or installed ACP program offered for session creation.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Agent {
    pub name: String,
    /// An identity UUID or registry id; absent for a program added by hand.
    pub id: Option<String>,
    pub workspace: Option<PathBuf>,
    pub mode: Mode,
}

/// The identity as the tools offer it for a new session.
impl From<&protocol::agent::Identity> for Agent {
    fn from(identity: &protocol::agent::Identity) -> Self {
        Self {
            name: identity.name.clone(),
            id: Some(identity.id.clone()),
            workspace: Some(identity.workspace.clone()),
            mode: identity.creation.resolve(None),
        }
    }
}

impl Agent {
    pub fn in_project(&self, project: &Path) -> bool {
        self.workspace
            .as_deref()
            .is_none_or(|workspace| workspace == project)
    }

    /// The identity or registry id, falling back to the program name.
    pub fn key(&self) -> &str {
        self.id.as_deref().unwrap_or(&self.name)
    }
}

/// The page a browser tool works on.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PageTarget {
    /// A browser tab of the project, by id; its front tab where `None`.
    Tab(Option<u64>),
    /// An app's page, by the id the window lists it with.
    App(u64),
    Artboard(Artboard),
}

/// One browser call, with where its answer goes.
pub struct Browse {
    pub project: PathBuf,
    pub target: PageTarget,
    pub act: Act,
    /// The page's answer, or why there is none.
    pub reply: mpsc::Sender<Result<Page, String>>,
}

/// Film `film` of the project at `project` as it shows at each of `at`, in
/// milliseconds; with `trying`, as with that shot's next take playing.
pub struct Frames {
    pub project: PathBuf,
    pub film: String,
    pub trying: Option<String>,
    pub at: Vec<u32>,
    /// The pictures, or why there are none.
    pub reply: mpsc::Sender<Result<Page, String>>,
}

/// An agent's change to the markdown of article `article` of the project at
/// `project`, answered with how many replacements it made once it is made,
/// or refused.
pub struct ArticleWrite {
    pub project: PathBuf,
    pub article: String,
    pub write: Write,
    pub reply: mpsc::Sender<Result<usize, String>>,
}

/// What an agent writes into an article's markdown.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Write {
    /// `old`'s one occurrence, or every one where `all`, gives way to `new`.
    Replace { old: String, new: String, all: bool },
    /// The markdown, whole.
    Rewrite(String),
}

/// A look at how the user's MCP servers stand from the project at `project`.
pub struct ServersCall {
    pub project: Option<PathBuf>,
    /// The session filed so is given its servers again before its next prompt.
    pub refresh: Option<String>,
    pub reply: mpsc::Sender<Servers>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Servers {
    pub servers: Vec<Server>,
    /// Whether the session named by [`ServersCall::refresh`] will be given
    /// them again.
    pub reopens: bool,
}

/// One of the user's MCP servers.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Server {
    pub name: String,
    /// Where it is, for one that is not a command.
    pub host: Option<String>,
    pub standing: Standing,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Standing {
    /// Turned off by the user.
    Off,
    Connecting,
    Connected {
        tools: usize,
    },
    /// It takes a sign-in only the user can make.
    SignIn,
    Failed(String),
}

/// An MCP server for the user to add, from the session filed under `session`.
/// Answered once the user is asked, or refused.
pub struct Suggestion {
    pub session: Option<String>,
    pub name: String,
    pub url: String,
    pub reply: mpsc::Sender<Result<Suggested, String>>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Suggested {
    Asked,
    /// The user has it, under this name.
    Held {
        name: String,
        enabled: bool,
    },
}

/// One call of the runtime's `tables` service, with where its answer goes.
pub struct TableCall {
    pub request: tables::Request,
    pub reply: mpsc::Sender<tables::Response>,
}

type Hand = Box<dyn Fn(Request) -> Result<(), String> + Send + Sync>;

type Shelf<H> = Box<dyn Fn(&mut dyn FnMut(&mut H)) + Send + Sync>;

type Search = Box<dyn Fn(&Path, &[Kind], &Query, &mpsc::Sender<Match>) + Send + Sync>;

type Move = Box<dyn Fn(PathBuf, String, PathBuf) -> Result<article::Held, String> + Send + Sync>;

type SetCover = Box<
    dyn Fn(PathBuf, String, Option<article::Cover>) -> Result<Option<PathBuf>, String>
        + Send
        + Sync,
>;

/// Hand the rail over, replacing the hand installed before. A request the
/// hand answers `Err` is refused with its text, and its reply is dropped.
pub fn install(hand: impl Fn(Request) -> Result<(), String> + Send + Sync + 'static) {
    if let Ok(mut held) = HAND.write() {
        *held = Some(Box::new(hand));
    }
}

/// Hand the articles over, as [`serve_boards`] hands the boards.
pub fn serve_articles(
    hand: impl Fn(&mut dyn FnMut(&mut (dyn articles::Handler + 'static))) + Send + Sync + 'static,
) {
    serve(&ARTICLES, Box::new(hand));
}

/// Hand the boards over, replacing the hand installed before: `hand` runs the
/// work it is given once, on the runtime's boards.
pub fn serve_boards(
    hand: impl Fn(&mut dyn FnMut(&mut (dyn boards::Handler + 'static))) + Send + Sync + 'static,
) {
    serve(&BOARDS, Box::new(hand));
}

/// Hand the canvases over, as [`serve_boards`] hands the boards.
pub fn serve_canvases(
    hand: impl Fn(&mut dyn FnMut(&mut (dyn canvases::Handler + 'static))) + Send + Sync + 'static,
) {
    serve(&CANVASES, Box::new(hand));
}

/// Hand the designs over, as [`serve_boards`] hands the boards.
pub fn serve_designs(
    hand: impl Fn(&mut dyn FnMut(&mut (dyn designs::Handler + 'static))) + Send + Sync + 'static,
) {
    serve(&DESIGNS, Box::new(hand));
}

/// Hand the films over, as [`serve_boards`] hands the boards.
pub fn serve_films(
    hand: impl Fn(&mut dyn FnMut(&mut (dyn films::Handler + 'static))) + Send + Sync + 'static,
) {
    serve(&FILMS, Box::new(hand));
}

/// Hand the search over, replacing the hand installed before: `hand` sends
/// every match of a query in the entries of the given kinds of the project at
/// a path, on the thread calling it.
pub fn serve_search(
    hand: impl Fn(&Path, &[Kind], &Query, &mpsc::Sender<Match>) + Send + Sync + 'static,
) {
    if let Ok(mut held) = SEARCH.write() {
        *held = Some(Box::new(hand));
    }
}

/// Every match of `query` in the entries of `kinds` of the project at
/// `project`, as the runtime searches them, on this thread.
pub(crate) fn search(project: &Path, kinds: &[Kind], query: &Query) -> Result<Vec<Match>, Trouble> {
    let held = SEARCH.read().map_err(|_| nobody())?;
    let Some(hand) = held.as_ref() else {
        return Err(nobody());
    };
    let (found, matches) = mpsc::channel();
    hand(project, kinds, query, &found);
    drop(found);
    Ok(matches.into_iter().collect())
}

/// Hand the article moves over, replacing the hand installed before: `hand`
/// carries an article of the project at the first path to the project at the
/// last, on the thread calling it, and answers it as it landed there.
pub fn serve_move(
    hand: impl Fn(PathBuf, String, PathBuf) -> Result<article::Held, String> + Send + Sync + 'static,
) {
    if let Ok(mut held) = MOVE.write() {
        *held = Some(Box::new(hand));
    }
}

/// Carry article `id` of the project at `from` to the project at `to`, on
/// this thread; answers it as it landed there, under the id it has there, or
/// why it did not move.
pub(crate) fn move_article(
    from: PathBuf,
    id: String,
    to: PathBuf,
) -> Result<Result<article::Held, String>, Trouble> {
    let held = MOVE.read().map_err(|_| nobody())?;
    let Some(hand) = held.as_ref() else {
        return Err(nobody());
    };
    Ok(hand(from, id, to))
}

/// Hand the article covers over, replacing the hand installed before:
/// `hand` puts a cover over an article of the project at the first path, on
/// the thread calling it, and answers where the cover is.
pub fn serve_cover(
    hand: impl Fn(PathBuf, String, Option<article::Cover>) -> Result<Option<PathBuf>, String>
    + Send
    + Sync
    + 'static,
) {
    if let Ok(mut held) = COVER.write() {
        *held = Some(Box::new(hand));
    }
}

/// Put `cover` over article `id` of the project at `project`, or take its
/// cover off for `None`, on this thread; answers where the cover is, or why
/// it was not set.
pub(crate) fn set_cover(
    project: PathBuf,
    id: String,
    cover: Option<article::Cover>,
) -> Result<Result<Option<PathBuf>, String>, Trouble> {
    let held = COVER.read().map_err(|_| nobody())?;
    let Some(hand) = held.as_ref() else {
        return Err(nobody());
    };
    Ok(hand(project, id, cover))
}

/// Run `work` on the runtime's boards, on this thread, with nothing else
/// reaching them meanwhile. `work` never calls this again.
pub(crate) fn boards<T>(
    work: impl FnOnce(&mut (dyn boards::Handler + 'static)) -> T,
) -> Result<T, Trouble> {
    reach(&BOARDS, work)
}

/// [`boards`], for the runtime's articles.
pub(crate) fn articles<T>(
    work: impl FnOnce(&mut (dyn articles::Handler + 'static)) -> T,
) -> Result<T, Trouble> {
    reach(&ARTICLES, work)
}

/// [`boards`], for the runtime's canvases.
pub(crate) fn canvases<T>(
    work: impl FnOnce(&mut (dyn canvases::Handler + 'static)) -> T,
) -> Result<T, Trouble> {
    reach(&CANVASES, work)
}

/// [`boards`], for the runtime's designs.
pub(crate) fn designs<T>(
    work: impl FnOnce(&mut (dyn designs::Handler + 'static)) -> T,
) -> Result<T, Trouble> {
    reach(&DESIGNS, work)
}

/// [`boards`], for the runtime's films.
pub(crate) fn films<T>(
    work: impl FnOnce(&mut (dyn films::Handler + 'static)) -> T,
) -> Result<T, Trouble> {
    reach(&FILMS, work)
}

fn serve<H: ?Sized>(shelf: &RwLock<Option<Shelf<H>>>, hand: Shelf<H>) {
    if let Ok(mut held) = shelf.write() {
        *held = Some(hand);
    }
}

fn reach<H: ?Sized, T>(
    shelf: &RwLock<Option<Shelf<H>>>,
    work: impl FnOnce(&mut H) -> T,
) -> Result<T, Trouble> {
    let held = shelf.read().map_err(|_| nobody())?;
    let Some(hand) = held.as_ref() else {
        return Err(nobody());
    };
    let mut work = Some(work);
    let mut out = None;
    hand(&mut |handler| {
        if let Some(work) = work.take() {
            out = Some(work(handler));
        }
    });
    out.ok_or_else(nobody)
}

/// The projects open, in the order they were opened. Empty with no hand.
pub fn open() -> Vec<PathBuf> {
    read(Request::Open).unwrap_or_default()
}

/// The offered agents.
pub fn agents() -> Vec<Agent> {
    read(Request::Agents).unwrap_or_default()
}

/// How a board a tool makes is laid out.
pub fn board_view() -> View {
    read(Request::BoardView).unwrap_or_default()
}

/// The entries on screen, in the order the window lays them out. Empty when
/// the window is on a chat, has nothing open, or there is no window.
pub fn shown() -> Vec<Shown> {
    read(Request::Shown)
        .and_then(Result::ok)
        .unwrap_or_default()
}

/// Whether a project at `path` is open.
///
/// Either spelling of it counts: `/tmp/x` and `/private/tmp/x` reach here as
/// one project.
pub fn is_open(path: &Path) -> bool {
    let settled = |path: &Path| path.canonicalize().unwrap_or_else(|_| path.to_path_buf());
    let want = settled(path);
    open()
        .iter()
        .any(|held| held == path || settled(held) == want)
}

/// Ask for the change, which is as far as a tool can take it.
pub(crate) fn ask(change: Change) -> Result<(), Trouble> {
    dispatch(Request::Change(change))
}

pub(crate) fn start(project: PathBuf, agent: String, message: String) -> Result<Started, Trouble> {
    let (reply, answer) = mpsc::channel();
    dispatch(Request::Start(Start {
        project,
        agent,
        message,
        reply,
    }))?;
    match answer.recv_timeout(START_TIMEOUT) {
        Ok(answer) => answer.map_err(Trouble::Refused),
        Err(mpsc::RecvTimeoutError::Timeout) => Err(Trouble::Refused(
            "Cydonia did not confirm session creation in time".to_owned(),
        )),
        Err(mpsc::RecvTimeoutError::Disconnected) => Err(Trouble::Refused(
            "Cydonia could not start the session".to_owned(),
        )),
    }
}

pub(crate) fn address(project: PathBuf, handle: String) -> Result<Addressed, Trouble> {
    read(|reply| {
        Request::Address(Address {
            project,
            handle,
            reply,
        })
    })
    .ok_or_else(|| Trouble::Refused("Cydonia did not find the agent in time".to_owned()))?
    .map_err(Trouble::Refused)
}

pub(crate) fn send(session: String, message: String) -> Result<(), Trouble> {
    let (reply, answer) = mpsc::channel();
    dispatch(Request::Send(Delivery {
        session,
        message,
        reply,
    }))?;
    match answer.recv_timeout(SEND_TIMEOUT) {
        Ok(sent) => sent.map_err(Trouble::Refused),
        Err(mpsc::RecvTimeoutError::Timeout) => Err(Trouble::Refused(
            "Cydonia did not take the message in time".to_owned(),
        )),
        Err(mpsc::RecvTimeoutError::Disconnected) => Err(Trouble::Refused(
            "Cydonia did not take the message".to_owned(),
        )),
    }
}

pub(crate) fn servers(
    project: Option<PathBuf>,
    refresh: Option<String>,
) -> Result<Servers, Trouble> {
    let (reply, answer) = mpsc::channel();
    dispatch(Request::Servers(ServersCall {
        project,
        refresh,
        reply,
    }))?;
    answer.recv_timeout(SERVERS_TIMEOUT).map_err(|_| {
        Trouble::Refused("Cydonia did not say how the MCP servers stand in time".to_owned())
    })
}

pub(crate) fn suggest(
    session: Option<String>,
    name: String,
    url: String,
) -> Result<Suggested, Trouble> {
    let (reply, answer) = mpsc::channel();
    dispatch(Request::Suggest(Suggestion {
        session,
        name,
        url,
        reply,
    }))?;
    match answer.recv_timeout(READ_TIMEOUT) {
        Ok(asked) => asked.map_err(Trouble::Refused),
        Err(_) => Err(Trouble::Refused(
            "Cydonia did not ask the user in time".to_owned(),
        )),
    }
}

/// Answers `Ok(None)` once `timeout` passes with the session unsettled.
pub(crate) fn wait(session: String, timeout: Duration) -> Result<Option<Settled>, Trouble> {
    let (reply, answer) = mpsc::channel();
    dispatch(Request::Wait(Wait { session, reply }))?;
    match answer.recv_timeout(timeout) {
        Ok(settled) => settled.map(Some).map_err(Trouble::Refused),
        Err(mpsc::RecvTimeoutError::Timeout) => Ok(None),
        Err(mpsc::RecvTimeoutError::Disconnected) => Err(Trouble::Refused(
            "the session closed before its turn ended".to_owned(),
        )),
    }
}

pub(crate) fn browse(project: PathBuf, target: PageTarget, act: Act) -> Result<Answer, Trouble> {
    pictured(|reply| {
        Request::Browse(Browse {
            project,
            target,
            act,
            reply,
        })
    })
}

/// Film `film` of the project at `project` as it shows at each of `at`, in
/// milliseconds; with `trying`, as with that shot's next take playing.
pub(crate) fn frames(
    project: PathBuf,
    film: String,
    trying: Option<String>,
    at: Vec<u32>,
) -> Result<Answer, Trouble> {
    pictured(|reply| {
        Request::Frames(Frames {
            project,
            film,
            trying,
            at,
            reply,
        })
    })
}

/// The page a window answers `request` with.
fn pictured(
    request: impl FnOnce(mpsc::Sender<Result<Page, String>>) -> Request,
) -> Result<Answer, Trouble> {
    let (reply, answer) = mpsc::channel();
    dispatch(request(reply))?;
    match answer.recv_timeout(BROWSE_TIMEOUT) {
        Ok(Ok(page)) => Ok(Answer::from(page)),
        Ok(Err(refused)) => Err(Trouble::Refused(refused)),
        Err(mpsc::RecvTimeoutError::Timeout) => Err(Trouble::Refused(
            "the browser did not answer in time".to_owned(),
        )),
        Err(mpsc::RecvTimeoutError::Disconnected) => {
            Err(Trouble::Refused("the browser did not answer".to_owned()))
        }
    }
}

/// Make `write` in article `article` of the project at `project`; answers how
/// many replacements it made.
pub(crate) fn write_article(
    project: PathBuf,
    article: String,
    write: Write,
) -> Result<usize, Trouble> {
    let (reply, answer) = mpsc::channel();
    dispatch(Request::Article(ArticleWrite {
        project,
        article,
        write,
        reply,
    }))?;
    match answer.recv_timeout(ARTICLE_TIMEOUT) {
        Ok(made) => made.map_err(Trouble::Refused),
        Err(mpsc::RecvTimeoutError::Timeout) => Err(Trouble::Refused(
            "the cydonia window did not make the edit in time".to_owned(),
        )),
        Err(mpsc::RecvTimeoutError::Disconnected) => {
            Err(Trouble::Refused("the edit was not made".to_owned()))
        }
    }
}

/// What the runtime answers `request` with.
pub(crate) fn table(request: tables::Request) -> Result<tables::Response, Trouble> {
    let (reply, answer) = mpsc::channel();
    dispatch(Request::Tables(TableCall { request, reply }))?;
    match answer.recv_timeout(TABLE_TIMEOUT) {
        Ok(response) => Ok(response),
        Err(mpsc::RecvTimeoutError::Timeout) => Err(Trouble::Refused(
            "Cydonia did not answer the table call in time".to_owned(),
        )),
        Err(mpsc::RecvTimeoutError::Disconnected) => Err(Trouble::Refused(
            "Cydonia did not answer the table call".to_owned(),
        )),
    }
}

/// What `request` is answered with, or `None` where it was refused or not
/// answered in time.
fn read<T>(request: impl FnOnce(mpsc::Sender<T>) -> Request) -> Option<T> {
    let (reply, answer) = mpsc::channel();
    dispatch(request(reply)).ok()?;
    answer.recv_timeout(READ_TIMEOUT).ok()
}

fn dispatch(request: Request) -> Result<(), Trouble> {
    let held = HAND.read().map_err(|_| nobody())?;
    let Some(hand) = held.as_ref() else {
        return Err(nobody());
    };
    hand(request).map_err(Trouble::Refused)
}

fn nobody() -> Trouble {
    Trouble::Refused("no cydonia runtime to ask".to_owned())
}

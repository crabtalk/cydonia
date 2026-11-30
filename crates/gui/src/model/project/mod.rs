//! A project: a directory, the sessions running in it, its boards and its
//! articles.
//!
//! Named by its [`ProjectId`] inside the app. Its path is what every session
//! in it is spawned with as its `cwd`, and what [`crate::model::state`]
//! persists.

use crate::{
    data::{Data, Home, Table as TableRecord},
    model::{
        article::{self, Article},
        canvas::Canvas,
        session::ChatSession,
        table::Table,
        watch::Watch,
        workspace::{Entry, Showing, Workspace},
    },
};
use artifact::{
    board::Board,
    canvas::Canvas as CanvasRecord,
    design::Design,
    kind::Kind,
    project::{Project as _, fs::Touched},
    text,
};
use bezel::gpui::{App, AppContext as _, Context, Entity};
use protocol::sessions::Handler as _;
use std::{
    cell::RefCell,
    cmp::Reverse,
    collections::{BTreeSet, HashMap},
    path::{Path, PathBuf},
    rc::Rc,
};

mod id;
pub use id::{ProjectId, ProjectIds};

/// What every entry has, whatever its kind. `touched` is in milliseconds.
#[derive(PartialEq)]
pub struct Facts {
    pub showing: Showing,
    pub title: String,
    pub label: String,
    pub number: Option<u64>,
    pub touched: u128,
    pub created: Option<u128>,
    pub archived: bool,
    /// Empty for a table, which carries none.
    pub labels: Vec<String>,
    /// The agent a session runs on; `None` for every other kind.
    pub agent: Option<String>,
    /// The prefix on a board's card handles.
    pub board_key: Option<String>,
}

/// A board a project holds: its id, which never changes, and the board, which
/// every view drawing any of it observes.
#[derive(Clone)]
pub struct HeldBoard {
    pub id: String,
    pub board: Entity<Board>,
}

impl HeldBoard {
    pub fn new(board: Board, cx: &mut App) -> Self {
        Self {
            id: board.id.clone(),
            board: cx.new(|_| board),
        }
    }
}

/// A session a project holds: its id, which never changes, and the session,
/// which every view drawing any of it observes.
#[derive(Clone)]
pub struct HeldSession {
    pub id: u64,
    pub chat: Entity<ChatSession>,
}

impl HeldSession {
    /// Hold session `id`, as the window shows it.
    pub fn show(id: u64, cx: &mut App) -> Option<Self> {
        let chat = crate::model::host::Host::show(cx, id)?;
        Some(Self { id, chat })
    }

    /// Hold a filed session, idle — see [`runtime::Runtime::restore`].
    pub fn restore(
        cwd: PathBuf,
        entry: protocol::agent::Agent,
        stored: Result<artifact::session::record::Record, artifact::session::summary::Summary>,
        identity: Option<(String, protocol::choices::Choices)>,
        cx: &mut App,
    ) -> Option<Self> {
        let id = crate::model::host::Host::run(cx, |runtime| {
            runtime.restore(cwd, entry, stored, identity)
        });
        Self::show(id, cx)
    }
}

#[derive(Clone)]
pub struct HeldDesign {
    pub id: String,
    pub design: Entity<Design>,
}

impl HeldDesign {
    pub(crate) fn new(record: Design, cx: &mut App) -> Self {
        Self {
            id: record.id.clone(),
            design: cx.new(|_| record),
        }
    }
}

pub struct HeldCanvas {
    pub id: String,
    pub canvas: Entity<Canvas>,
}

impl HeldCanvas {
    pub fn new(record: CanvasRecord, store: artifact::project::fs::Project, cx: &mut App) -> Self {
        Self {
            id: record.id.clone(),
            canvas: cx.new(|cx| Canvas::new(record, store, cx)),
        }
    }
}

#[derive(Clone)]
pub struct HeldTable {
    pub key: String,
    pub table: Entity<Table>,
}

impl HeldTable {
    pub fn new(record: TableRecord, data: Rc<RefCell<Data>>, cx: &mut App) -> Self {
        Self {
            key: record.key.clone(),
            table: cx.new(|_| Table::new(record, data)),
        }
    }
}

/// Which kinds a run of watched paths names, each read again whole except
/// boards, which are read by id where the paths name them.
struct Reread {
    articles: bool,
    canvases: bool,
    designs: bool,
    data: bool,
    /// `Some(None)` reads every board.
    boards: Option<Option<BTreeSet<String>>>,
}

impl Reread {
    fn of(paths: Option<&[PathBuf]>) -> Self {
        let mut reread = Self {
            articles: false,
            canvases: false,
            designs: false,
            data: false,
            boards: None,
        };
        let everything = Self {
            articles: true,
            canvases: true,
            designs: true,
            data: true,
            boards: Some(None),
        };
        let Some(paths) = paths else {
            return everything;
        };
        for path in paths {
            match Touched::of(path) {
                Touched::Articles => reread.articles = true,
                Touched::Canvases => reread.canvases = true,
                Touched::Designs => reread.designs = true,
                Touched::Data => reread.data = true,
                Touched::Boards => reread.boards = Some(None),
                Touched::Board(id) => match &mut reread.boards {
                    Some(Some(ids)) => {
                        ids.insert(id);
                    }
                    Some(None) => {}
                    None => reread.boards = Some(Some(BTreeSet::from([id]))),
                },
                Touched::Everything => return everything,
            }
        }
        reread
    }
}

pub struct Project {
    pub id: ProjectId,
    pub path: PathBuf,
    pub sessions: Vec<HeldSession>,
    pub active: Option<u64>,
    pub boards: Vec<HeldBoard>,
    /// Which board the board pane shows.
    pub board: Option<usize>,
    pub articles: Vec<Article>,
    pub canvases: Vec<HeldCanvas>,
    pub canvas: Option<usize>,
    pub designs: Vec<HeldDesign>,
    pub design: Option<usize>,
    /// Which article the article pane shows.
    pub article: Option<usize>,
    pub data: Option<Rc<RefCell<Data>>>,
    pub tables: Vec<HeldTable>,
    pub table: Option<usize>,
    /// Whether the sidebar shows what is under this project's heading.
    pub expanded: bool,
    /// The one label the sidebar lists this project's entries by, or every
    /// entry. Runtime only: a relaunch lists them all.
    pub label: Option<String>,
    /// The watch on this project's `.cydonia/`, once it is up. Held here so
    /// closing the project drops it, which is what takes the watch down.
    pub watch: Option<Watch>,
}

impl Project {
    pub fn new(id: ProjectId, path: PathBuf, cx: &mut App) -> Self {
        let store = artifact::project::fs::Project::new(&path);
        let mut this = Self {
            id,
            boards: store
                .boards()
                .into_iter()
                .map(|board| HeldBoard::new(board, cx))
                .collect(),
            articles: article::list(&path),
            canvases: store
                .canvases()
                .into_iter()
                .map(|record| HeldCanvas::new(record, store.clone(), cx))
                .collect(),
            canvas: None,
            designs: store
                .designs()
                .into_iter()
                .map(|record| HeldDesign::new(record, cx))
                .collect(),
            design: None,
            data: Data::attach(&Home::Project(path.clone()))
                .map(|data| Rc::new(RefCell::new(data))),
            path,
            sessions: Vec::new(),
            active: None,
            board: None,
            article: None,
            tables: Vec::new(),
            table: None,
            expanded: true,
            label: None,
            watch: None,
        };
        this.reload_tables(cx);
        this
    }

    /// The board whose key is `key`, matched as a handle matches it.
    pub fn keyed_board(&self, key: &str, cx: &App) -> Option<&Entity<Board>> {
        self.boards
            .iter()
            .map(|held| &held.board)
            .find(|board| board.read(cx).keyed(key))
    }

    /// The board listed at `ix`.
    pub fn board<'a>(&self, ix: usize, cx: &'a App) -> Option<&'a Board> {
        Some(self.boards.get(ix)?.board.read(cx))
    }

    /// Re-read what `paths` name — see [`Touched`] — and merge it into what
    /// is held. `None` re-reads everything. Answers whether a board or the
    /// list of tables moved.
    pub fn reload(
        &mut self,
        paths: Option<&[PathBuf]>,
        shown: &[Entry],
        cx: &mut Context<Workspace>,
    ) -> bool {
        let reread = Reread::of(paths);
        // The store can appear long after the project was opened, and an agent
        // making one is exactly the case this watch is here for.
        if reread.data && self.data.is_none() {
            self.data = Data::attach(&Home::Project(self.path.clone()))
                .map(|data| Rc::new(RefCell::new(data)));
        }
        if reread.articles {
            self.reload_articles(cx);
        }
        if reread.canvases {
            self.reload_canvases(cx);
        }
        if reread.designs {
            self.reload_designs(paths, shown, cx);
        }
        let boards = match reread.boards {
            Some(None) => self.reload_boards(cx),
            Some(Some(ids)) => self.reload_named_boards(&ids, cx),
            None => false,
        };
        let before = self.shape();
        if reread.data {
            self.reload_tables(cx);
        }
        boards || before != self.shape()
    }

    fn shape(&self) -> Vec<String> {
        self.tables.iter().map(|table| table.key.clone()).collect()
    }

    /// Re-list the articles and merge the re-read into what is open.
    ///
    /// Held by path across the merge, not by index, and for the reason
    /// [`Self::reload_tables`] holds by key: the list is ordered by when each
    /// was last written, so one article changing can move every other one.
    fn reload_articles(&mut self, cx: &mut Context<Workspace>) {
        let open = self.open_article().map(Path::to_path_buf);
        let mut held: HashMap<PathBuf, Article> = self
            .articles
            .drain(..)
            .map(|article| (article.path.clone(), article))
            .collect();
        self.articles = article::list(&self.path)
            .into_iter()
            .map(|fresh| match held.remove(&fresh.path) {
                // Already on screen — the document under it and its undo
                // history stay where they are.
                Some(mut article) => {
                    article.adopt(&fresh, cx);
                    article
                }
                None => fresh,
            })
            .collect();
        self.article = open.and_then(|path| self.articles.iter().position(|at| at.path == path));
    }

    /// The file the article pane is showing, if it is showing one.
    fn open_article(&self) -> Option<&Path> {
        let article = self.articles.get(self.article?)?;
        Some(&article.path)
    }

    /// The same, for boards. Nothing here is a live surface, so the merge is
    /// only about not disturbing a board the re-read did not change — see
    /// [`Board::adopt`], whose answer is carried out of here.
    fn reload_boards(&mut self, cx: &mut App) -> bool {
        let open = self
            .board
            .and_then(|ix| self.boards.get(ix))
            .map(|held| held.id.clone());
        let mut held: HashMap<String, HeldBoard> = self
            .boards
            .drain(..)
            .map(|held| (held.id.clone(), held))
            .collect();
        let mut moved = false;
        let fresh = self.store().boards();
        self.boards = fresh
            .into_iter()
            .map(|fresh| match held.remove(&fresh.id) {
                // The entity stays, so every view drawing the board keeps
                // drawing it: what changes is what it holds.
                Some(kept) => {
                    kept.board.update(cx, |board, cx| {
                        if board.adopt(fresh) {
                            moved = true;
                            cx.notify();
                        }
                    });
                    kept
                }
                None => HeldBoard::new(fresh, cx),
            })
            .collect();
        self.board = open.and_then(|id| self.boards.iter().position(|at| at.id == id));
        moved
    }

    /// [`Self::reload_boards`] for the boards `ids` alone, read one at a
    /// time. A board that needs its key or ids minted is minted by the whole
    /// read, which this falls back to.
    fn reload_named_boards(&mut self, ids: &BTreeSet<String>, cx: &mut App) -> bool {
        let store = self.store();
        let fresh: Vec<(&String, Option<Board>)> =
            ids.iter().map(|id| (id, store.board(id))).collect();
        let unsettled = fresh.iter().any(|(_, board)| {
            board
                .as_ref()
                .is_some_and(|board| board.key.is_empty() || board.clone().mint_ids())
        });
        if unsettled {
            return self.reload_boards(cx);
        }
        let open = self
            .board
            .and_then(|ix| self.boards.get(ix))
            .map(|held| held.id.clone());
        let mut moved = false;
        for (id, board) in fresh {
            let held = self.boards.iter().position(|held| &held.id == id);
            match (held, board) {
                (Some(ix), Some(fresh)) => self.boards[ix].board.update(cx, |board, cx| {
                    if board.adopt(fresh) {
                        moved = true;
                        cx.notify();
                    }
                }),
                (Some(ix), None) => {
                    self.boards.remove(ix);
                }
                (None, Some(fresh)) => self.boards.push(HeldBoard::new(fresh, cx)),
                (None, None) => {}
            }
        }
        self.boards
            .sort_by_key(|held| Reverse(held.board.read(cx).touched));
        self.board = open.and_then(|id| self.boards.iter().position(|at| at.id == id));
        moved
    }

    fn reload_canvases(&mut self, cx: &mut App) {
        let open = self
            .canvas
            .and_then(|ix| self.canvases.get(ix))
            .map(|held| held.id.clone());
        let mut held: HashMap<String, HeldCanvas> = self
            .canvases
            .drain(..)
            .map(|held| (held.id.clone(), held))
            .collect();
        let store = self.store();
        self.canvases = store
            .canvases()
            .into_iter()
            .map(|record| match held.remove(&record.id) {
                Some(kept) => {
                    kept.canvas
                        .update(cx, |canvas, cx| canvas.adopt(record, cx));
                    kept
                }
                None => HeldCanvas::new(record, store.clone(), cx),
            })
            .collect();
        self.canvas = open.and_then(|id| self.canvas_ix(&id));
    }

    fn reload_designs(&mut self, paths: Option<&[PathBuf]>, shown: &[Entry], cx: &mut App) {
        let open = self
            .design
            .and_then(|ix| self.designs.get(ix))
            .map(|held| held.id.clone());
        let mut held: HashMap<String, HeldDesign> = self
            .designs
            .drain(..)
            .map(|held| (held.id.clone(), held))
            .collect();
        let store = self.store();
        self.designs = store
            .designs()
            .into_iter()
            .map(|mut record| match held.remove(&record.id) {
                Some(kept) => {
                    let dir = Path::new(artifact::design::DIR).join(&record.id);
                    let touched = paths.is_none_or(|paths| {
                        paths
                            .iter()
                            .any(|path| path.starts_with(&dir) || dir.starts_with(path))
                    });
                    let previous = kept.design.read(cx);
                    if touched || previous.version != record.version {
                        if shown
                            .iter()
                            .any(|entry| entry.project == self.id && entry.id == record.id)
                        {
                            store.load_design_revisions(&mut record);
                        }
                        kept.design.update(cx, |held, cx| {
                            if *held != record {
                                *held = record;
                                cx.notify();
                            }
                        });
                    }
                    kept
                }
                None => HeldDesign::new(record, cx),
            })
            .collect();
        self.design = open.and_then(|id| self.design_ix(&id));
    }

    pub fn reload_tables(&mut self, cx: &mut App) {
        let Some(data) = self.data.clone() else {
            return;
        };
        let records = match data.borrow().list() {
            Ok(records) => records,
            Err(error) => {
                for held in &self.tables {
                    held.table.update(cx, |table, cx| {
                        table.error = Some(error.to_string());
                        cx.notify();
                    });
                }
                return;
            }
        };
        let open = self
            .table
            .and_then(|ix| self.tables.get(ix))
            .map(|held| held.key.clone());
        let mut held: HashMap<_, _> = self
            .tables
            .drain(..)
            .map(|held| (held.key.clone(), held))
            .collect();
        self.tables = records
            .into_iter()
            .map(|record| match held.remove(&record.key) {
                Some(held) => {
                    held.table.update(cx, |table, cx| table.adopt(record, cx));
                    held
                }
                None => HeldTable::new(record, data.clone(), cx),
            })
            .collect();
        self.table = open.and_then(|key| self.table_ix(&key));
    }

    pub fn load_table(&self, ix: usize, cx: &mut App) {
        if let Some(held) = self.tables.get(ix) {
            held.table.update(cx, |table, cx| table.load(cx));
        }
    }

    /// Where this project's work is kept — see [`artifact::project::fs::Project`].
    pub fn store(&self) -> artifact::project::fs::Project {
        artifact::project::fs::Project::new(&self.path)
    }

    /// The tab's label: the directory's own name, or the whole path when it
    /// has none (`/`).
    pub fn name(&self) -> String {
        self.path
            .file_name()
            .map(|name| name.to_string_lossy().into_owned())
            .unwrap_or_else(|| self.path.display().to_string())
    }

    pub fn session<'a>(&self, id: u64, cx: &'a App) -> Option<&'a ChatSession> {
        Some(self.session_entity(id)?.read(cx))
    }

    pub fn session_entity(&self, id: u64) -> Option<&Entity<ChatSession>> {
        self.sessions
            .iter()
            .find(|held| held.id == id)
            .map(|held| &held.chat)
    }

    /// The sessions, read.
    pub fn chats<'a>(&'a self, cx: &'a App) -> impl Iterator<Item = &'a ChatSession> + 'a {
        self.sessions.iter().map(|held| held.chat.read(cx))
    }

    /// The sessions not archived, most recently touched first, without the
    /// articles' threads.
    pub fn recent_sessions<'a>(&'a self, cx: &'a App) -> Vec<&'a ChatSession> {
        let mut chats: Vec<&ChatSession> = self
            .chats(cx)
            .filter(|chat| !chat.closed && chat.article.is_none())
            .collect();
        chats.sort_by_key(|chat| std::cmp::Reverse(chat.touched()));
        chats
    }

    /// The entry a stored id names: a session by its record, every other kind
    /// by its id or key.
    pub fn stored(&self, kind: Kind, id: &str, cx: &App) -> Option<Showing> {
        let ix = self.stored_ix(kind, id, cx)?;
        Some(match kind {
            Kind::Session => Showing::Session(self.sessions[ix].chat.read(cx).id),
            Kind::Board => Showing::Board(self.boards[ix].id.clone()),
            Kind::Article => Showing::Article(self.articles[ix].id.clone()),
            Kind::Table => Showing::Table(self.tables[ix].key.clone()),
            Kind::Canvas => Showing::Canvas(self.canvases[ix].id.clone()),
            Kind::Design => Showing::Design(self.designs[ix].id.clone()),
            Kind::App => return None,
        })
    }

    /// Where the entry a stored id names is listed among its kind.
    pub fn stored_ix(&self, kind: Kind, id: &str, cx: &App) -> Option<usize> {
        match kind {
            Kind::Session => self
                .sessions
                .iter()
                .position(|held| held.chat.read(cx).navigation_key().as_deref() == Some(id)),
            Kind::Board => self.board_ix(id),
            Kind::Article => self.article_ix(id),
            Kind::Table => self.table_ix(id),
            Kind::Canvas => self.canvas_ix(id),
            Kind::Design => self.design_ix(id),
            Kind::App => None,
        }
    }

    /// What the entry `showing` names carries, whatever its kind.
    pub fn facts(&self, showing: &Showing, cx: &App) -> Option<Facts> {
        Some(self.facts_at(showing.kind(), self.ix_of(showing)?, cx))
    }

    /// Every entry of `kind`, in list order.
    pub fn every<'a>(&'a self, kind: Kind, cx: &'a App) -> impl Iterator<Item = Facts> + 'a {
        let len = match kind {
            Kind::Session => self.sessions.len(),
            Kind::Board => self.boards.len(),
            Kind::Article => self.articles.len(),
            Kind::Table => self.tables.len(),
            Kind::Canvas => self.canvases.len(),
            Kind::Design => self.designs.len(),
            Kind::App => 0,
        };
        (0..len).map(move |ix| self.facts_at(kind, ix, cx))
    }

    /// The facts of the `ix`th entry of `kind`. Panics past the end.
    pub fn facts_at(&self, kind: Kind, ix: usize, cx: &App) -> Facts {
        match kind {
            Kind::Session => {
                let chat = self.sessions[ix].chat.read(cx);
                Facts {
                    showing: Showing::Session(chat.id),
                    title: chat.title.clone(),
                    label: chat.label(),
                    number: chat.number,
                    touched: chat.touched(),
                    created: None,
                    archived: chat.closed,
                    labels: chat.labels.clone(),
                    agent: Some(chat.entry.name.clone()),
                    board_key: None,
                }
            }
            Kind::Board => {
                let board = self.boards[ix].board.read(cx);
                Facts {
                    showing: Showing::Board(board.id.clone()),
                    title: board.name.clone(),
                    label: board.label().to_owned(),
                    number: board.number,
                    touched: board.touched,
                    created: board.created,
                    archived: board.archived,
                    labels: board.labels.clone(),
                    agent: None,
                    board_key: (!board.key.is_empty()).then(|| board.key.clone()),
                }
            }
            Kind::Article => {
                let article = &self.articles[ix];
                Facts {
                    showing: Showing::Article(article.id.clone()),
                    title: article.title.clone(),
                    label: article.label().to_owned(),
                    number: article.number,
                    touched: article.touched,
                    created: article.created,
                    archived: article.archived,
                    labels: article.labels.clone(),
                    agent: None,
                    board_key: None,
                }
            }
            Kind::Table => {
                let table = &self.tables[ix].table.read(cx).record;
                Facts {
                    showing: Showing::Table(table.key.clone()),
                    title: table.name.clone(),
                    label: table.name.clone(),
                    number: table.number,
                    touched: table.touched_ms(),
                    created: Some(table.created_ms()),
                    archived: table.archived,
                    labels: Vec::new(),
                    agent: None,
                    board_key: None,
                }
            }
            Kind::Canvas => {
                let canvas = &self.canvases[ix].canvas.read(cx).record;
                Facts {
                    showing: Showing::Canvas(canvas.id.clone()),
                    title: canvas.label().to_owned(),
                    label: canvas.label().to_owned(),
                    number: canvas.number,
                    touched: canvas.touched,
                    created: canvas.created,
                    archived: canvas.archived,
                    labels: canvas.labels.clone(),
                    agent: None,
                    board_key: None,
                }
            }
            Kind::Design => {
                let design = &self.designs[ix].design.read(cx);
                Facts {
                    showing: Showing::Design(design.id.clone()),
                    title: design.label().to_owned(),
                    label: design.label().to_owned(),
                    number: design.number,
                    touched: design.touched,
                    created: design.created(),
                    archived: design.archived,
                    labels: design.labels.clone(),
                    agent: None,
                    board_key: None,
                }
            }
            Kind::App => unreachable!("an app is no project's entry"),
        }
    }

    /// The start of the `ix`th entry of `kind` as plain text: an article's
    /// body, a session's last response from the agent, a board's description
    /// or, for a board without one, its newest card. Empty for a table.
    /// Panics past the end.
    pub fn preview_at(&self, kind: Kind, ix: usize, cx: &App) -> String {
        match kind {
            Kind::Session => self.sessions[ix].chat.read(cx).preview(),
            Kind::Board => {
                let board = self.boards[ix].board.read(cx);
                match board.description.is_empty() {
                    false => text::preview(&board.description),
                    true => board
                        .newest_card()
                        .map(|card| text::preview(&card.text))
                        .unwrap_or_default(),
                }
            }
            Kind::Article => self.articles[ix].preview().to_owned(),
            Kind::Table => String::new(),
            Kind::Design => self.designs[ix]
                .design
                .read(cx)
                .artboards
                .iter()
                .map(|page| page.title.as_str())
                .collect::<Vec<_>>()
                .join(", "),
            Kind::Canvas => self.canvases[ix]
                .canvas
                .read(cx)
                .record
                .document
                .nodes
                .iter()
                .filter_map(|node| node.text.as_deref())
                .map(text::preview)
                .collect::<Vec<_>>()
                .join(" "),
            Kind::App => unreachable!("an app is no project's entry"),
        }
    }

    /// Where the entry `showing` names is listed among its kind.
    pub fn ix_of(&self, showing: &Showing) -> Option<usize> {
        match showing {
            Showing::Session(id) => self.sessions.iter().position(|held| held.id == *id),
            Showing::Board(id) => self.board_ix(id),
            Showing::Article(id) => self.article_ix(id),
            Showing::Table(key) => self.table_ix(key),
            Showing::Canvas(id) => self.canvas_ix(id),
            Showing::Design(id) => self.design_ix(id),
        }
    }

    /// Where the board with `id` is listed.
    pub fn board_ix(&self, id: &str) -> Option<usize> {
        self.boards.iter().position(|board| board.id == id)
    }

    /// Where the article with `id` is listed.
    pub fn article_ix(&self, id: &str) -> Option<usize> {
        self.articles.iter().position(|article| article.id == id)
    }

    pub fn canvas_ix(&self, id: &str) -> Option<usize> {
        self.canvases.iter().position(|held| held.id == id)
    }

    pub fn design_ix(&self, id: &str) -> Option<usize> {
        self.designs.iter().position(|held| held.id == id)
    }

    pub fn entries<'a>(&'a self, cx: &'a App) -> impl Iterator<Item = Facts> + 'a {
        Kind::ALL
            .into_iter()
            .flat_map(move |kind| self.every(kind, cx))
    }

    /// Where the table with `key` is listed.
    pub fn table_ix(&self, key: &str) -> Option<usize> {
        self.tables.iter().position(|table| table.key == key)
    }

    pub fn active_session<'a>(&self, cx: &'a App) -> Option<&'a ChatSession> {
        self.active.and_then(|id| self.session(id, cx))
    }
}

#[cfg(test)]
#[path = "../../../tests/unit/archive_boards.rs"]
mod archive_tests;

#[cfg(test)]
#[path = "../../../tests/unit/tables.rs"]
mod table_tests;

#[cfg(test)]
#[path = "../../../tests/unit/design_reload.rs"]
mod design_reload_tests;

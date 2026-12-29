//! A project: a directory, the sessions running in it, its boards and its
//! articles.
//!
//! Named by its [`ProjectId`] inside the app, by its machine and its path.
//! Its path is what every session in it is spawned with as its `cwd`, and, on
//! this machine, what [`crate::model::state`] persists.

use crate::model::{
    article::Article,
    canvas::Canvas,
    host::Host,
    mirror::Mirror,
    session::{ChatSession, SessionId},
    table::Table,
    workspace::{Entry, Showing},
};
use artifact::{
    board::Board,
    canvas::Canvas as CanvasRecord,
    design::Design,
    film::Film,
    kind::Kind,
    project::{Root, fs::Touched},
    session::number::Number,
    table::Table as TableRecord,
    text,
};
use bezel::gpui::{App, AppContext as _, Entity};
use protocol::{articles, boards, canvases, designs, films, sessions};
use std::{collections::HashMap, path::PathBuf};

mod id;
pub use id::{Machine, ProjectId, ProjectIds};

/// What every entry has, whatever its kind. `touched` is in milliseconds.
#[derive(PartialEq)]
pub struct Facts {
    pub showing: Showing,
    pub title: String,
    pub label: String,
    /// What it is called by: `#12`, or `@claude#3` for a session numbered
    /// among its agent's.
    pub number: Option<Number>,
    /// The numbers a session had before — see
    /// [`protocol::session::State::former`]. Empty for every other kind.
    pub former: Vec<Number>,
    pub touched: u128,
    pub created: Option<u128>,
    pub archived: bool,
    /// Empty for a table, which carries none.
    pub labels: Vec<String>,
    /// The id of the agent identity a session runs as; `None` for every
    /// other kind, and for a session started before identities.
    pub identity: Option<String>,
    /// The client a session talks to, by name; `None` for every other kind.
    pub client: Option<String>,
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
    pub id: SessionId,
    pub chat: Entity<ChatSession>,
}

impl HeldSession {
    /// Hold session `id`, as the window shows it.
    pub fn show(id: SessionId, cx: &mut App) -> Option<Self> {
        let chat = Host::show(cx, id)?;
        Some(Self { id, chat })
    }

    /// Hold a filed session, idle — see [`runtime::Runtime::restore`].
    pub fn restore(
        cwd: PathBuf,
        entry: protocol::agent::Agent,
        stored: Result<artifact::session::record::Record, artifact::session::summary::Summary>,
        identity: Option<(String, Option<protocol::choices::Choices>)>,
        cx: &mut App,
    ) -> Option<Self> {
        let id = Host::local(cx, |runtime| {
            sessions::Handler::restore(runtime, cwd, entry, stored, identity)
        });
        Self::show(SessionId::local(id), cx)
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

#[derive(Clone)]
pub struct HeldFilm {
    pub id: String,
    pub film: Entity<Film>,
}

impl HeldFilm {
    pub(crate) fn new(record: Film, cx: &mut App) -> Self {
        Self {
            id: record.id.clone(),
            film: cx.new(|_| record),
        }
    }
}

pub struct HeldCanvas {
    pub id: String,
    pub canvas: Entity<Canvas>,
}

impl HeldCanvas {
    pub fn new(record: CanvasRecord, machine: Machine, project: PathBuf, cx: &mut App) -> Self {
        Self {
            id: record.id.clone(),
            canvas: cx.new(|cx| Canvas::new(record, machine, project, cx)),
        }
    }
}

/// A table of the project: the entity of its record, which is also the
/// sheet stored under its key, and one for each of its other sheets.
#[derive(Clone)]
pub struct HeldTable {
    pub key: String,
    pub table: Entity<Table>,
    /// The sheets stored under keys of their own, by id.
    sheets: Vec<(u32, Entity<Table>)>,
}

impl HeldTable {
    pub fn new(record: TableRecord, machine: Machine, project: PathBuf, cx: &mut App) -> Self {
        let mut held = Self {
            key: record.key.clone(),
            table: cx.new(|_| Table::new(record.clone(), machine, project)),
            sheets: Vec::new(),
        };
        held.adopt_sheets(&record, cx);
        held
    }

    /// Take `record` as the table stands.
    fn adopt(&mut self, record: TableRecord, cx: &mut App) {
        self.adopt_sheets(&record, cx);
        self.table.update(cx, |table, cx| table.adopt(record, cx));
    }

    /// Hold an entity for each sheet of `record` stored under a key of its
    /// own, keeping those already held.
    fn adopt_sheets(&mut self, record: &TableRecord, cx: &mut App) {
        let (machine, project) = {
            let table = self.table.read(cx);
            (table.machine, table.project.clone())
        };
        let mut held = std::mem::take(&mut self.sheets);
        self.sheets = record
            .sheets
            .iter()
            .filter(|sheet| sheet.key != record.key)
            .map(|sheet| {
                let own = TableRecord {
                    number: None,
                    key: sheet.key.clone(),
                    name: sheet.name.clone(),
                    columns: sheet.columns.clone(),
                    column_layout: sheet.column_layout.clone(),
                    rows: sheet.rows,
                    sheets: Vec::new(),
                    ..record.clone()
                };
                match held.iter().position(|(id, table)| {
                    *id == sheet.id && table.read(cx).record.key == sheet.key
                }) {
                    Some(at) => {
                        let (id, table) = held.swap_remove(at);
                        table.update(cx, |table, cx| table.adopt(own, cx));
                        (id, table)
                    }
                    None => (
                        sheet.id,
                        cx.new(|_| Table::new(own, machine, project.clone())),
                    ),
                }
            })
            .collect();
    }

    /// The entity of the sheet `sheet`, or of the first; `None` where the
    /// table has no such sheet.
    pub fn sheet(&self, sheet: Option<u32>, cx: &App) -> Option<Entity<Table>> {
        let record = &self.table.read(cx).record;
        let held = match sheet {
            Some(id) => record.sheets.iter().find(|held| held.id == id)?,
            None => match record.sheets.first() {
                Some(first) => first,
                None => return Some(self.table.clone()),
            },
        };
        if held.key == record.key {
            return Some(self.table.clone());
        }
        self.sheets
            .iter()
            .find(|(id, _)| *id == held.id)
            .map(|(_, table)| table.clone())
    }
}

/// Whether a run of changed paths names the tables, which the window reads
/// itself.
pub(crate) fn tables_touched(paths: &[PathBuf]) -> bool {
    paths
        .iter()
        .any(|path| matches!(Touched::of(path), Touched::Data | Touched::Everything))
}

pub struct Project {
    pub id: ProjectId,
    /// The machine it is on, as its id names it.
    pub machine: Machine,
    pub path: PathBuf,
    /// What the sidebar and the tabs call it — [`protocol::project::Project`].
    pub name: String,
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
    pub films: Vec<HeldFilm>,
    pub film: Option<usize>,
    /// Which article the article pane shows.
    pub article: Option<usize>,
    pub tables: Vec<HeldTable>,
    pub table: Option<usize>,
    /// Whether the sidebar shows what is under this project's heading.
    pub expanded: bool,
    /// The one label the sidebar lists this project's entries by, or every
    /// entry. Runtime only: a relaunch lists them all.
    pub label: Option<String>,
}

impl Project {
    /// The window's hold on `project` on `machine`, its tables not yet
    /// listed.
    pub fn new(id: ProjectId, machine: Machine, project: protocol::project::Project) -> Self {
        let protocol::project::Project { path, name } = project;
        Self {
            id,
            machine,
            boards: Vec::new(),
            articles: Vec::new(),
            canvases: Vec::new(),
            canvas: None,
            designs: Vec::new(),
            design: None,
            films: Vec::new(),
            film: None,
            path,
            name,
            sessions: Vec::new(),
            active: None,
            board: None,
            article: None,
            tables: Vec::new(),
            table: None,
            expanded: true,
            label: None,
        }
    }

    /// Where its entries are under its directory, on its machine.
    pub fn root(&self) -> Root {
        Root::new(self.path.clone())
    }

    /// Where its entries' files are read on this desktop: its directory on
    /// this machine, and where the mirror links them for a saved one.
    pub fn local_root(&self, cx: &App) -> Root {
        Root::new(Mirror::local(cx, self.machine, &self.path))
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

    /// Have the runtime read the articles, boards, canvases, designs and films
    /// again off disk; they arrive as its events, the revisions of their
    /// pages read for the designs and films in `shown`.
    pub fn reload(&mut self, shown: &[Entry], cx: &mut App) {
        let shown = |kind| {
            shown
                .iter()
                .filter(|entry| entry.project == self.id && entry.kind == kind)
                .map(|entry| entry.id.clone())
                .collect()
        };
        let project = self.path.clone();
        let machine = self.machine;
        Host::call(
            cx,
            machine,
            articles::Request::reload {
                project: project.clone(),
            },
        )
        .detach();
        Host::call(
            cx,
            machine,
            canvases::Request::reload {
                project: project.clone(),
            },
        )
        .detach();
        Host::call(
            cx,
            machine,
            designs::Request::reload {
                project: project.clone(),
                paths: None,
                shown: shown(Kind::Design),
            },
        )
        .detach();
        Host::call(
            cx,
            machine,
            films::Request::reload {
                project: project.clone(),
                paths: None,
                shown: shown(Kind::Film),
            },
        )
        .detach();
        Host::call(
            cx,
            machine,
            boards::Request::reload {
                project,
                boards: None,
            },
        )
        .detach();
    }

    /// Take the tables as listed, held tables kept by key; an error is shown
    /// on every table held. Answers whether the list of tables moved.
    pub fn take_tables(&mut self, listed: Result<Vec<TableRecord>, String>, cx: &mut App) -> bool {
        let records = match listed {
            Ok(records) => records,
            Err(error) => {
                for held in &self.tables {
                    held.table.update(cx, |table, cx| {
                        table.error = Some(error.clone());
                        cx.notify();
                    });
                }
                return false;
            }
        };
        let before: Vec<String> = self.tables.iter().map(|table| table.key.clone()).collect();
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
                Some(mut held) => {
                    held.adopt(record, cx);
                    held
                }
                None => HeldTable::new(record, self.machine, self.path.clone(), cx),
            })
            .collect();
        self.table = open.and_then(|key| self.table_ix(&key));
        !self.tables.iter().map(|table| &table.key).eq(before.iter())
    }

    /// Hold the table `record`, just made, ahead of the list that will carry
    /// it. Answers where it is.
    pub fn hold_table(&mut self, record: TableRecord, cx: &mut App) -> usize {
        if let Some(ix) = self.table_ix(&record.key) {
            return ix;
        }
        let held = HeldTable::new(record, self.machine, self.path.clone(), cx);
        self.tables.insert(0, held);
        self.table = self.table.map(|ix| ix + 1);
        0
    }

    pub fn load_table(&self, ix: usize, cx: &mut App) {
        if let Some(held) = self.tables.get(ix) {
            held.table.update(cx, |table, cx| table.load(cx));
        }
    }

    pub fn session<'a>(&self, id: u64, cx: &'a App) -> Option<&'a ChatSession> {
        Some(self.session_entity(id)?.read(cx))
    }

    pub fn session_entity(&self, id: u64) -> Option<&Entity<ChatSession>> {
        self.sessions
            .iter()
            .find(|held| held.id.id == id)
            .map(|held| &held.chat)
    }

    /// The sessions, read.
    pub fn chats<'a>(&'a self, cx: &'a App) -> impl Iterator<Item = &'a ChatSession> + 'a {
        self.sessions.iter().map(|held| held.chat.read(cx))
    }

    /// The sessions not archived, most recently touched first.
    pub fn recent_sessions<'a>(&'a self, cx: &'a App) -> Vec<&'a ChatSession> {
        let mut chats: Vec<&ChatSession> = self.chats(cx).filter(|chat| !chat.closed).collect();
        chats.sort_by_key(|chat| std::cmp::Reverse(chat.touched()));
        chats
    }

    /// The entry a stored id names: a session by its record, every other kind
    /// by its id or key.
    pub fn stored(&self, kind: Kind, id: &str, cx: &App) -> Option<Showing> {
        let ix = self.stored_ix(kind, id, cx)?;
        Some(match kind {
            Kind::Session => Showing::Session(self.sessions[ix].id),
            Kind::Board => Showing::Board(self.boards[ix].id.clone()),
            Kind::Article => Showing::Article(self.articles[ix].id.clone()),
            Kind::Table => Showing::Table(self.tables[ix].key.clone()),
            Kind::Canvas => Showing::Canvas(self.canvases[ix].id.clone()),
            Kind::Design => Showing::Design(self.designs[ix].id.clone()),
            Kind::Film => Showing::Film(self.films[ix].id.clone()),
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
            Kind::Film => self.film_ix(id),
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
            Kind::Film => self.films.len(),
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
                    showing: Showing::Session(chat.session),
                    title: chat.title.clone(),
                    label: chat.label(),
                    number: chat.number.clone(),
                    former: chat.former.clone(),
                    touched: chat.touched(),
                    created: None,
                    archived: chat.closed,
                    labels: chat.labels.clone(),
                    identity: chat.identity.clone(),
                    client: Some(chat.entry.name.clone()),
                    board_key: None,
                }
            }
            Kind::Board => {
                let board = self.boards[ix].board.read(cx);
                Facts {
                    showing: Showing::Board(board.id.clone()),
                    title: board.name.clone(),
                    label: board.label().to_owned(),
                    number: board.number.map(Number::project),
                    former: Vec::new(),
                    touched: board.touched,
                    created: board.created,
                    archived: board.archived,
                    labels: board.labels.clone(),
                    identity: None,
                    client: None,
                    board_key: (!board.key.is_empty()).then(|| board.key.clone()),
                }
            }
            Kind::Article => {
                let article = &self.articles[ix];
                Facts {
                    showing: Showing::Article(article.id.clone()),
                    title: article.title.clone(),
                    label: article.label().to_owned(),
                    number: article.number.map(Number::project),
                    former: Vec::new(),
                    touched: article.touched,
                    created: article.created,
                    archived: article.archived,
                    labels: article.labels.clone(),
                    identity: None,
                    client: None,
                    board_key: None,
                }
            }
            Kind::Table => {
                let table = &self.tables[ix].table.read(cx).record;
                Facts {
                    showing: Showing::Table(table.key.clone()),
                    title: table.name.clone(),
                    label: table.name.clone(),
                    number: table.number.map(Number::project),
                    former: Vec::new(),
                    touched: table.touched_ms(),
                    created: Some(table.created_ms()),
                    archived: table.archived,
                    labels: Vec::new(),
                    identity: None,
                    client: None,
                    board_key: None,
                }
            }
            Kind::Canvas => {
                let canvas = &self.canvases[ix].canvas.read(cx).record;
                Facts {
                    showing: Showing::Canvas(canvas.id.clone()),
                    title: canvas.label().to_owned(),
                    label: canvas.label().to_owned(),
                    number: canvas.number.map(Number::project),
                    former: Vec::new(),
                    touched: canvas.touched,
                    created: canvas.created,
                    archived: canvas.archived,
                    labels: canvas.labels.clone(),
                    identity: None,
                    client: None,
                    board_key: None,
                }
            }
            Kind::Design => {
                let design = &self.designs[ix].design.read(cx);
                Facts {
                    showing: Showing::Design(design.id.clone()),
                    title: design.label().to_owned(),
                    label: design.label().to_owned(),
                    number: design.number.map(Number::project),
                    former: Vec::new(),
                    touched: design.touched,
                    created: design.created(),
                    archived: design.archived,
                    labels: design.labels.clone(),
                    identity: None,
                    client: None,
                    board_key: None,
                }
            }
            Kind::Film => {
                let film = &self.films[ix].film.read(cx);
                Facts {
                    showing: Showing::Film(film.id.clone()),
                    title: film.label().to_owned(),
                    label: film.label().to_owned(),
                    number: film.number.map(Number::project),
                    former: Vec::new(),
                    touched: film.touched,
                    created: film.created(),
                    archived: film.archived,
                    labels: film.labels.clone(),
                    identity: None,
                    client: None,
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
            Kind::Article => self.articles[ix].preview(cx).to_owned(),
            Kind::Table => String::new(),
            Kind::Design => self.designs[ix]
                .design
                .read(cx)
                .artboards
                .iter()
                .map(|page| page.title.as_str())
                .collect::<Vec<_>>()
                .join(", "),
            Kind::Film => self.films[ix]
                .film
                .read(cx)
                .shots
                .iter()
                .map(|shot| shot.title.as_str())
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
            Showing::Film(id) => self.film_ix(id),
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

    pub fn film_ix(&self, id: &str) -> Option<usize> {
        self.films.iter().position(|held| held.id == id)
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

//! Cydonia's contract with a machine: the services its runtime answers, and
//! the state and events they carry. Builds without the runtime, a store or an
//! async runtime, so any client of a machine can link it.

use agent::{Agent, Identity, Interactive, Roster};
use article::Cover;
use artifact::{
    article::{comments::Comments, properties::CommentDisplay},
    board::{Landed, View},
    canvas::Document,
    design::{Artboard as Sheet, Cell},
    film::{
        NewShot, Shot, ShotChange,
        caption::NewCaption,
        sound::{Sound, SoundChange},
    },
    kind::Kind,
    session::{mode::Mode as SessionMode, record::Record, summary::Summary},
    table::{
        ColType, Column, ColumnFormat, Table,
        rows::{self, Edit, Revision, Rows},
    },
    web::Viewport,
};
use board::{Held, Shelf};
use choices::{Choices, Offers};
use cydonia_acp_proto::SessionConfigOptionValue;
use file::Change;
use project::Project;
use serde_json::{Map, Value};
use session::{Opening, Settled, Standing, State};
use skills::{Harness, Skill};
use std::path::PathBuf;
use table::{Listing, Sort};
use team::Team;
use window::{Act, Artboard, Page, Selected, Served, Shown, Viewed};

/// The protocol version a client and a machine exchange when one attaches.
/// Any change to a service's requests, responses, events or snapshot changes
/// it.
pub const VERSION: u32 = 37;

pub mod agent;
pub mod app;
pub mod article;
pub mod board;
pub mod canvas;
pub mod choices;
pub mod design;
pub mod file;
pub mod film;
pub mod project;
pub mod session;
pub mod table;
pub mod team;
pub mod window;

cupola::service! {
    /// The sessions a machine runs and the agents they talk to.
    pub service sessions {
        const NAME = "sessions";
        type Event = session::Change;
        type Snapshot = Vec<State>;
        /// Open a session; answers its id. One shown in the transcript is
        /// filed and gets an agent at once; a terminal run is started through
        /// [`terminals`], refused where no window serves it.
        fn open(opening: Opening) -> u64;
        /// Open a session as the agent identity `identity` keeps, in its
        /// project, the machine's program for it and its choices on, `seed`
        /// its first prompt; `mode` in place of the identity's own. Refused,
        /// in words, where the identity or its program is gone.
        fn open_as(identity: String, seed: Option<String>, mode: Option<SessionMode>) -> Result<u64, String>;
        /// Hold a filed session, idle. Its transcript is read when the record
        /// is given, and left on disk otherwise. `identity` is the identity it
        /// is filed as, with the choices it takes from it; without them it
        /// keeps its own.
        fn restore(
            cwd: PathBuf,
            entry: Agent,
            stored: Result<Record, Summary>,
            identity: Option<(String, Option<Choices>)>
        ) -> u64;
        /// A new session holding `source`'s turns before `before`.
        fn fork(source: u64, before: usize) -> Option<u64>;
        /// Let a session go, and its agent with it. Its file stays.
        fn remove(session: u64);
        /// Let a session go and delete its file and its choices, after every
        /// write already asked for.
        fn delete(session: u64);
        /// Run the session as the identity `identity`, with its choices where
        /// it runs its program, and its own otherwise.
        fn adopt(session: u64, identity: String);
        /// Read the transcript back off disk; `false` where it would not read.
        fn load_history(session: u64) -> bool;
        /// Leave an archived session's transcript on disk, where what is on
        /// disk is what it holds. `saving` is a draft write on its way.
        fn unload_history(session: u64, saving: bool);
        /// The id the session is filed under, minted and written now if it has
        /// none.
        fn mint_record(session: u64) -> Option<String>;
        /// Give the session a written file, even before its first prompt.
        fn retain(session: u64) -> Option<String>;
        /// Save a conversation after its first prompt or fork.
        fn flush(session: u64);
        fn set_draft(session: u64, draft: String);
        /// Write the draft.
        fn save_draft(session: u64);
        /// Cut the transcript back to before the user message at `at`, and
        /// answer that message.
        fn rewind(session: u64, at: usize) -> Option<String>;
        /// Point the session at an agent again.
        fn resume(session: u64);
        /// Archive: close the connection and keep the transcript.
        fn close(session: u64);
        fn unarchive(session: u64);
        /// Send now, or queue for whenever there is an agent to send it to.
        fn send(session: u64, content: String);
        /// Send as a person typing into the session would: its transcript
        /// read back, an archived session brought back into use, and an idle
        /// one pointed at its agent again. Refused where the session is not
        /// held, or where it has no agent and `[features] sessions` is off;
        /// the latter is said in the session too.
        fn deliver(session: u64, content: String) -> Result<(), String>;
        /// The turn the session ended on, once nothing is in flight or queued.
        fn settled(session: u64) -> Option<Settled>;
        /// Cancel the turn in flight.
        fn cancel(session: u64);
        /// What the agent offers the session, and what it is on.
        fn offered(session: u64) -> Offers;
        /// What `agent` last offered in the project at `cwd`.
        fn offers(cwd: PathBuf, agent: Agent) -> Offers;
        /// Switch the agent's mode; answers whether the agent offers it. An
        /// offered mode is kept as the choice of the identity the session
        /// runs as, where it runs that identity's program, and as the
        /// project's default for its program otherwise.
        fn set_mode(session: u64, mode: String) -> bool;
        /// Set a config option; answers whether the agent offers it. An
        /// offered value is kept as [`Self::set_mode`] keeps a mode.
        fn set_config(session: u64, config: String, value: SessionConfigOptionValue) -> bool;
        /// Say something in the session's transcript.
        fn notice(session: u64, failed: bool, text: String);
        /// Answer the pending permission request with this option.
        fn respond_permission(session: u64, option: String);
        /// Take back the `ix`th waiting prompt, and answer it.
        fn unqueue(session: u64, ix: usize) -> Option<String>;
        fn rename(session: u64, name: Option<String>);
        /// The agent's rename of its own session.
        fn retitle(session: u64, title: String);
        /// The title the agent sets on a terminal run's terminal, with the
        /// mark of its work in progress taken off. An empty one is ignored.
        fn terminal_title(session: u64, title: String);
        fn label(session: u64, labels: Vec<String>);
        /// Point the session at the program it runs now.
        fn set_entry(session: u64, entry: Agent);
        /// How a terminal run's process stands, from the window running it.
        /// One that exited archives the session; one that failed leaves it
        /// where it is, to be resumed.
        fn terminal(session: u64, standing: Standing);
    }
}

cupola::service! {
    /// The agent identities a machine keeps, and their teams. A change to an
    /// identity renumbers its sessions by its handle, and gives those on its
    /// program its choices.
    pub service agents {
        const NAME = "agents";
        type Event = Roster;
        type Snapshot = Roster;
        /// Keep a new identity, under its handle, or with none one made from
        /// its name, suffixed clear of those taken; answers it as kept.
        /// Refused, in words, where its handle is taken or it would not
        /// write.
        fn create(identity: Identity) -> Result<Identity, String>;
        /// Write `identity` over the one with its id, its former handles
        /// aside; with no handle, under the one its name makes. Refused, in
        /// words and changing nothing, where the identity is gone, its handle
        /// is another's or it would not write.
        fn update(identity: Identity) -> Result<(), String>;
        /// Give the identity this display name. Its handle stays. `false`
        /// where it is gone or would not write.
        fn rename(identity: String, name: String) -> bool;
        /// Remove the identity, its directory with it, and take it out of its
        /// team. Its sessions stay in their projects, orphaned. `false` where
        /// it is already gone.
        fn remove(identity: String) -> bool;
        /// Keep a new team after the last one, holding nothing, called
        /// [`Roster::free_team_name`] where its name is blank; answers it as
        /// kept. Refused, in words, where it would not write.
        fn create_team(team: Team) -> Result<Team, String>;
        /// Give the team with `team`'s id its name, description and icon; a
        /// blank name leaves its name as it was, and its identities stay.
        /// Refused, in words and changing nothing, where the team is gone or
        /// it would not write.
        fn update_team(team: Team) -> Result<(), String>;
        /// Delete the team. Its identities are then in none. `false`,
        /// changing nothing, where it is gone or would not write.
        fn delete_team(team: String) -> bool;
        /// Move the team to place `to` among the teams, the last where it is
        /// past them. `false` as [`Self::delete_team`] answers it.
        fn move_team(team: String, to: usize) -> bool;
        /// Put the identity at place `to` in `team`, the last where it is
        /// past its identities, taking it out of the team it was in; in no
        /// team for `None`. `false`, changing nothing, where either is gone
        /// or it would not write.
        fn place(identity: String, team: Option<String>, to: usize) -> bool;
    }
}

cupola::service! {
    /// The projects a machine holds open: their stores, the numbers their
    /// entries are referred to by, the labels those entries carry, searches
    /// across them and the tokens their agents spent.
    pub service projects {
        const NAME = "projects";
        type Event = project::Event;
        type Snapshot = Vec<Project>;
        /// Open the project at `path`; answers it. Its filed sessions are
        /// held, idle, each announced after the project. A path to a
        /// directory already open answers that project and opens nothing.
        fn open_project(path: PathBuf) -> Project;
        /// Write the welcome project at `path` where no directory is there,
        /// on the runtime's writer, then open it as `open_project` does.
        /// Where it could not be written, nothing opens.
        fn open_welcome(path: PathBuf);
        /// Close the project opened at `path`, or at another path to its
        /// directory.
        fn close_project(path: PathBuf);
        /// The project-wide number entry `id` of `kind` is referred to by,
        /// issued on first ask. `None` where the project's registry cannot be
        /// read or written.
        fn number(project: PathBuf, kind: Kind, id: String) -> Option<u64>;
        /// Give the entry exactly `labels`, normalised. A session is named by
        /// the record it is filed under.
        fn label_entry(project: PathBuf, kind: Kind, id: String, labels: Vec<String>);
        /// Rename label `from` to `to` on every entry of every open project.
        /// Onto a label already in use, the two become one.
        fn rename_label(from: String, to: String);
        /// Take label `name` off every entry of every open project.
        fn delete_label(name: String);
        /// Every article, board, session, canvas and design of the open
        /// projects holding `query`, a literal matched ignoring case, each
        /// once: answered off the runtime's thread with
        /// [`project::Event::Found`] carrying `ticket`. What the runtime
        /// holds of an entry is searched as it holds it, the rest off disk.
        fn search(query: String, ticket: u64);
        /// The tokens Claude Code and Codex spent in the open projects'
        /// directories over the `days` up to today, read from each project's
        /// index of their logs: answered off the runtime's thread with
        /// [`project::Event::Usage`] carrying `ticket`. With `refresh`, the
        /// logs are read for what was appended since the index last read
        /// them.
        fn usage(days: u32, refresh: bool, ticket: u64);
    }
}

cupola::service! {
    /// The tables of a machine's projects: their stores, their pages, every
    /// edit to them and their exports. A project is named by its path; a table
    /// by its key, its display name or its reference (`#12`). A call on rows or columns names a
    /// sheet by the key it is stored under; the table's own key names the
    /// sheet stored under it. Every write but `write_table` answers
    /// after it is committed and puts [`table::Event::Written`] in the
    /// outbox, or [`table::Event::Removed`] for `remove_table`. A project with
    /// no table database lists no tables and refuses every other call but
    /// `create_table`, which makes the database. The snapshot lists the open
    /// projects' tables alone.
    pub service tables {
        const NAME = "tables";
        type Event = table::Event;
        type Snapshot = Vec<Listing>;
        /// The tables, last written first.
        fn list_tables(project: PathBuf) -> Result<Vec<Table>, String>;
        /// Ask for the tables as `list_tables` lists them, once every call
        /// asked before with a ticket is answered. Answered later with
        /// [`table::Event::Listed`] carrying `ticket`.
        fn fetch_tables(project: PathBuf, ticket: u64);
        /// One table as it stands; named by a sheet's key, the table it is a
        /// sheet of.
        fn read_table(project: PathBuf, table: String) -> Result<Table, String>;
        /// Make a table. `key` is derived from `name` where it is `None`.
        fn create_table(
            project: PathBuf,
            name: String,
            key: Option<String>,
            columns: Vec<Column>
        ) -> Result<Table, String>;
        /// Ask for a page of `limit` rows from `offset`, ordered on `sort` or
        /// the table's own order. Answered later with
        /// [`table::Event::Paged`] carrying `ticket`; pages are read in the
        /// order they were asked for.
        fn read_page(
            project: PathBuf,
            table: String,
            sort: Option<Sort>,
            offset: i64,
            limit: i64,
            ticket: u64
        );
        /// A page of rows, read now.
        fn page(
            project: PathBuf,
            table: String,
            sort: Option<Sort>,
            offset: i64,
            limit: i64
        ) -> Result<rows::Page, String>;
        /// The rows `range` (`B2:D10`, `C:C`, `3:5`) spans on the sheet
        /// `table`, at most `limit` of them from its first, holding only its
        /// columns, in the sheet's own order.
        fn read_range(
            project: PathBuf,
            table: String,
            range: String,
            limit: i64
        ) -> Result<rows::Page, String>;
        /// Write `values`, rows of values in `range`'s shape, into the cells
        /// it names on the sheet `table`, in one transaction.
        fn write_range(
            project: PathBuf,
            table: String,
            range: String,
            values: Vec<Vec<Value>>
        ) -> Result<(), String>;
        /// Run one read-only `SELECT`.
        fn query(project: PathBuf, sql: String) -> Result<Rows, String>;
        /// Give the table another display name; its key stays.
        fn rename_table(project: PathBuf, table: String, name: String) -> Result<Table, String>;
        /// Add a sheet, last, named `name` or `Sheet` and its number;
        /// answers the table after.
        fn add_sheet(project: PathBuf, table: String, name: Option<String>) -> Result<Table, String>;
        /// Rename the sheet `sheet`, by its id or its name; answers the
        /// table after.
        fn rename_sheet(
            project: PathBuf,
            table: String,
            sheet: String,
            name: String
        ) -> Result<Table, String>;
        /// Delete the sheet `sheet`, by its id or its name, and its rows;
        /// never the table's last. Answers the table after.
        fn delete_sheet(project: PathBuf, table: String, sheet: String) -> Result<Table, String>;
        fn archive_table(project: PathBuf, table: String, archived: bool) -> Result<(), String>;
        /// Delete the table and its rows; answers the key it had.
        fn remove_table(project: PathBuf, table: String) -> Result<String, String>;
        /// Write cells in one transaction. A `revision` other than the
        /// table's now refuses the whole batch.
        fn write_cells(
            project: PathBuf,
            table: String,
            edits: Vec<Edit>,
            revision: Option<Revision>
        ) -> Result<(), String>;
        /// Append rows by column name; answers their row ids in order.
        fn insert_rows(
            project: PathBuf,
            table: String,
            rows: Vec<Map<String, Value>>
        ) -> Result<Vec<i64>, String>;
        /// Append `count` empty rows; answers their row ids in order.
        fn add_rows(project: PathBuf, table: String, count: i64) -> Result<Vec<i64>, String>;
        fn delete_rows(project: PathBuf, table: String, rowids: Vec<i64>) -> Result<(), String>;
        /// Delete every row whose `column` holds `value`.
        fn delete_where(
            project: PathBuf,
            table: String,
            column: String,
            value: Value
        ) -> Result<(), String>;
        /// Put `row` after `after` or before `before`. A `revision` other
        /// than the table's now refuses it.
        fn move_row(
            project: PathBuf,
            table: String,
            row: i64,
            after: Option<i64>,
            before: Option<i64>,
            revision: Revision
        ) -> Result<(), String>;
        /// Add `column` holding `kind`, or rename or retype the column it
        /// names; answers the columns after.
        fn write_column(
            project: PathBuf,
            table: String,
            column: String,
            kind: Option<ColType>,
            rename: Option<String>
        ) -> Result<Vec<Column>, String>;
        /// Delete a column and its values; answers the columns after.
        fn delete_column(project: PathBuf, table: String, column: String) -> Result<Vec<Column>, String>;
        /// Add an option to a select column, or rename `previous` and every
        /// cell holding it.
        fn write_option(
            project: PathBuf,
            table: String,
            column: String,
            previous: Option<String>,
            name: String
        ) -> Result<(), String>;
        fn set_column_width(project: PathBuf, table: String, column: String, width: u32) -> Result<(), String>;
        fn set_column_format(
            project: PathBuf,
            table: String,
            column: String,
            format: ColumnFormat
        ) -> Result<(), String>;
        /// Put `column` after `after` or before `before`.
        fn move_column(
            project: PathBuf,
            table: String,
            column: String,
            after: Option<String>,
            before: Option<String>
        ) -> Result<(), String>;
        /// Make `write` on the tables thread, after every read and write asked
        /// before it. Answered later with [`table::Event::Written`] carrying
        /// `ticket` in its answer, or [`table::Event::Refused`].
        fn write_table(project: PathBuf, table: String, write: table::Write, ticket: u64);
        /// Write the table as an `.xlsx` at `to`, ordered on `sort`.
        /// Answered later with [`table::Event::Exported`].
        fn export_table(project: PathBuf, table: String, sort: Option<Sort>, to: PathBuf);
        /// Continue a page at its revision. Answered with [`table::Event::Continued`].
        fn read_more(
            project: PathBuf,
            table: String,
            sort: Option<Sort>,
            after: rows::Continuation,
            limit: i64,
            ticket: u64
        );
    }
}

cupola::service! {
    /// The boards of the projects a machine holds, and every write to them
    /// and their cards. A board is named by its id, a column and a card by
    /// theirs. A call on a board the project does not hold changes nothing,
    /// and answers `false`, `None` or a refusal where it answers at all.
    pub service boards {
        const NAME = "boards";
        type Event = board::Event;
        type Snapshot = Vec<Shelf>;
        /// The boards of the project at `project`, most recently written
        /// first. A directory not open is read as it is on disk.
        fn list(project: PathBuf) -> Result<Vec<Held>, String>;
        /// Make a board, keyed `key` where that is free among the project's
        /// boards, or by a key derived from `name` where `key` is blank.
        fn create(project: PathBuf, name: String, key: String, view: View) -> Result<Held, String>;
        /// Name the board `name`, and key it `key` where given: every card
        /// naming one of its cards names it again under the new key.
        fn rename(project: PathBuf, board: String, name: String, key: Option<String>) -> Result<(), String>;
        fn describe(project: PathBuf, board: String, description: String) -> bool;
        /// Give the board exactly `labels`, normalised.
        fn label(project: PathBuf, board: String, labels: Vec<String>) -> bool;
        fn archive(project: PathBuf, board: String, archived: bool) -> bool;
        fn set_view(project: PathBuf, board: String, view: View) -> bool;
        /// Delete the board and its cards, and take them off the lists of
        /// every card naming one.
        fn remove(project: PathBuf, board: String) -> bool;
        /// Add a column at the end, or beside `beside` (after it where
        /// `after`); answers its id.
        fn add_column(
            project: PathBuf,
            board: String,
            name: String,
            beside: Option<String>,
            after: bool
        ) -> Option<String>;
        fn rename_column(project: PathBuf, board: String, column: String, name: String) -> bool;
        /// Put the column in front of `before`, or at the end.
        fn move_column(project: PathBuf, board: String, column: String, before: Option<String>) -> bool;
        fn fold_column(project: PathBuf, board: String, column: String, collapsed: bool) -> bool;
        /// Drop an empty column; a column holding cards is refused.
        fn remove_column(project: PathBuf, board: String, column: String) -> bool;
        /// Add a card at the end of the column, or at its head; answers its
        /// id. `session` is recorded as the session that last held it.
        fn add_card(
            project: PathBuf,
            board: String,
            column: String,
            text: String,
            head: bool,
            session: Option<String>
        ) -> Option<String>;
        fn rewrite_card(project: PathBuf, board: String, card: String, text: String) -> bool;
        /// Give `page` exactly `text`, where what it says now is `base` or
        /// `text`. Refused, in words, where it changed since, where the card
        /// is gone, and for an empty card.
        fn rewrite_page(project: PathBuf, board: String, page: artifact::board::Page, base: String, text: String) -> Result<(), String>;
        /// Tag the card busy or not; `session`, where given, is recorded as
        /// the session that last held it.
        fn set_busy(project: PathBuf, board: String, card: String, busy: bool, session: Option<String>) -> bool;
        /// Record `session` as the session that last held the card.
        fn hold(project: PathBuf, board: String, card: String, session: String) -> bool;
        /// Move the card into `column` of its board, in front of `before` or
        /// at the end.
        fn move_card(project: PathBuf, board: String, card: String, column: String, before: Option<String>) -> bool;
        /// Carry the card to board `to_board` of the project at `to_project`,
        /// with its files, under a handle of that board's; every card naming
        /// it names it there. Lands in `column`, else in the column of the
        /// name it left, else in the first.
        fn carry_card(
            project: PathBuf,
            board: String,
            card: String,
            to_project: PathBuf,
            to_board: String,
            column: Option<String>
        ) -> Result<Landed, String>;
        /// Take the card off its board, and off the lists of every card
        /// naming it.
        fn remove_card(project: PathBuf, board: String, card: String) -> bool;
        /// Give the card exactly `blockers` to wait on, each a reference as
        /// its project writes it, and name it back on each; answers the list
        /// as written. Refused with the first reference that names no card.
        fn set_blockers(project: PathBuf, board: String, card: String, blockers: Vec<String>) -> Result<Vec<String>, String>;
        /// Read the boards `boards` of the project again off disk, or every
        /// one where `None`, once the writes asked for before have landed.
        fn reload(project: PathBuf, boards: Option<Vec<String>>);
    }
}

cupola::service! {
    /// What the directories of a machine's projects hold: their
    /// repositories' changes and patches, their file trees and the changes
    /// made under them, the files under a tracked path and their bytes, the
    /// skills the agents read, and the directories a project can be opened
    /// in. Each read runs off the caller's thread and answers later with the
    /// [`file::Event`] carrying its `ticket`, in the order the reads were
    /// asked for.
    pub service files {
        const NAME = "files";
        type Event = file::Event;
        type Snapshot = file::Snapshot;
        /// The repository holding `cwd`, and its changes.
        fn status(cwd: PathBuf, ticket: u64);
        /// The patch of `change` in the repository at `root`, and with
        /// `sources` the file on each side of it.
        fn diff(root: PathBuf, change: Change, sources: bool, ticket: u64);
        /// The tree under `root`: the rows of `root` and of each directory in
        /// `expanded`, or with a `query` every row whose name holds it,
        /// ignoring case.
        fn tree(root: PathBuf, expanded: Vec<PathBuf>, query: String, ticket: u64);
        /// The directories in `path`, or in the machine's home directory
        /// where `None`.
        fn directories(path: Option<PathBuf>, ticket: u64);
        /// Report what changes under `root`, outside its `.cydonia/`, as
        /// [`file::Event::Changed`] until as many `unwatch` calls as `watch`
        /// calls are made.
        fn watch(root: PathBuf);
        fn unwatch(root: PathBuf);
        /// Report every file under `path`, a directory or a file, with its
        /// content hash as [`file::Event::Hashed`], now and after anything
        /// under it changes, until as many `untrack` calls as `track` calls
        /// are made. Under a project's `.cydonia/`, changes are seen while
        /// the project is open.
        fn track(path: PathBuf);
        fn untrack(path: PathBuf);
        /// The bytes of the file at `path` from `offset`, at most 1 MiB.
        fn read(path: PathBuf, offset: u64, ticket: u64);
        /// Put `bytes` in the file at `path` whole, on the runtime's writer,
        /// making its directory where it is missing. With `over`, the file
        /// is replaced only while its content hashes to `over`, as
        /// `artifact::project::version_of` hashes it.
        fn write(
            path: PathBuf,
            #[serde(with = "cupola::wire::bytes::raw")]
            bytes: Vec<u8>,
            over: Option<String>,
            ticket: u64
        );
        /// The skills each of `harnesses` reads, over `projects`.
        fn skills(harnesses: Vec<Harness>, projects: Vec<PathBuf>, ticket: u64);
        /// Switch `skill` on or off in its agent's own settings, on the
        /// runtime's writer. Its files are left as they are.
        fn switch_skill(skill: Skill, on: bool, ticket: u64);
    }
}

cupola::service! {
    /// The pages of a machine's MCP servers, and the requests they make of
    /// their own server. Each is answered later with the [`app::Event`]
    /// carrying its `ticket`, as its server answers. A server that is a command
    /// is the one running in `project`, or in the home directory without one.
    pub service apps {
        const NAME = "apps";
        type Event = app::Event;
        type Snapshot = ();
        /// Call the tool `tool` of `server` with no arguments, for the user to
        /// open its page. Refused unless the server marks the tool as one to
        /// open. Made on nothing but the user's own action. Unless `again`,
        /// what [`Self::kept`] has answers instead of a call, where its page
        /// saved its place.
        fn open(server: String, tool: String, again: bool, ticket: u64);
        /// What the last [`Self::open`] of the tool came to. Calls nothing.
        fn kept(server: String, tool: String, ticket: u64);
        /// The page `uri` names on the server `server`.
        fn page(server: String, project: Option<PathBuf>, uri: String, ticket: u64);
        /// What call `call` of session `session` was made with and answered,
        /// for one the session holds without them.
        fn data(session: u64, call: String, ticket: u64);
        /// What the page of call `call` of `server` saved of its place: a call
        /// in session `session`, or one a tab shows.
        fn placed(session: Option<u64>, server: String, call: String, ticket: u64);
        /// Keep `state`, as JSON, as that page's place, or drop what it saved.
        /// It goes with the call: with its session, or once a tab's page is
        /// opened again.
        fn save_place(session: Option<u64>, server: String, call: String, state: Option<String>, ticket: u64);
        /// Make the page's request `method` of the server `server`, with
        /// `params` as JSON: a call of a tool the server lets its pages call, a
        /// read of a resource, or a listing. Any other is refused.
        fn request(server: String, project: Option<PathBuf>, method: String, params: String, ticket: u64);
    }
}

cupola::service! {
    /// The canvases of the projects a machine holds, and every write to them.
    /// A canvas is named by its id. A call on a canvas the project does not
    /// hold changes nothing, and answers `false`, `None` or a refusal.
    pub service canvases {
        const NAME = "canvases";
        type Event = canvas::Event;
        type Snapshot = Vec<canvas::Shelf>;
        /// The canvases of the project at `project`, most recently written
        /// first. A directory not open is read as it is on disk.
        fn list(project: PathBuf) -> Result<Vec<canvas::Held>, String>;
        fn read(project: PathBuf, canvas: String) -> Option<canvas::Held>;
        /// Make a canvas holding `document`.
        fn create(project: PathBuf, title: String, document: Document) -> Result<canvas::Held, String>;
        /// Make a canvas of the `.canvas` file at `source`, with the files
        /// its nodes name, on the runtime's writer; answers later with the
        /// [`canvas::Event::Imported`] carrying `ticket`.
        fn import(project: PathBuf, source: PathBuf, ticket: u64);
        /// Give the canvas `document`, where `version` is the canvas's
        /// version. A save another writer's change on disk refuses arrives as
        /// [`canvas::Event::Refused`].
        fn save(project: PathBuf, canvas: String, document: Document, version: String) -> Result<canvas::Held, String>;
        /// Apply `edit` to the canvas, where `version` is the canvas's
        /// version. Refused, in words, for a graph `edit` would leave
        /// invalid. Over another writer's change on disk, made again on the
        /// canvas as disk holds it.
        fn edit(project: PathBuf, canvas: String, edit: artifact::canvas::Edit, version: String) -> Result<canvas::Held, String>;
        fn rename(project: PathBuf, canvas: String, title: String) -> bool;
        /// Give the canvas exactly `labels`, normalised.
        fn label(project: PathBuf, canvas: String, labels: Vec<String>) -> bool;
        fn archive(project: PathBuf, canvas: String, archived: bool) -> bool;
        /// Delete the canvas and its files.
        fn remove(project: PathBuf, canvas: String) -> bool;
        /// Read the project's canvases again off disk, once the writes asked
        /// for before have landed.
        fn reload(project: PathBuf);
    }
}

cupola::service! {
    /// The designs of the projects a machine holds, their artboards, and
    /// every write to them. A design is named by its id, an artboard by its.
    /// A call on a design the project does not hold changes nothing, and
    /// answers `false` or a refusal. A write over another writer's change on
    /// disk is made again on the design as disk holds it.
    pub service designs {
        const NAME = "designs";
        type Event = design::Event;
        type Snapshot = Vec<design::Shelf>;
        /// The designs of the project at `project`, most recently written
        /// first. A directory not open is read as it is on disk.
        fn list(project: PathBuf) -> Result<Vec<design::Held>, String>;
        fn read(project: PathBuf, design: String) -> Option<design::Held>;
        fn create(project: PathBuf, title: String) -> Result<design::Held, String>;
        fn rename(project: PathBuf, design: String, title: String) -> bool;
        /// Give the design exactly `labels`, normalised.
        fn label(project: PathBuf, design: String, labels: Vec<String>) -> bool;
        fn archive(project: PathBuf, design: String, archived: bool) -> bool;
        fn set_viewport(project: PathBuf, design: String, viewport: Viewport) -> bool;
        /// Put each artboard named at its cell, in order, as
        /// [`artifact::design::Design::place`] does.
        fn place(project: PathBuf, design: String, cells: Vec<(String, Cell)>) -> bool;
        /// Add an empty artboard, its directory made now, at `cell` or after
        /// the last artboard in its row; answers it.
        fn add_artboard(project: PathBuf, design: String, title: String, cell: Option<Cell>) -> Result<Sheet, String>;
        /// Add a copy of artboard `artboard` of design `from_design` in the
        /// project at `from` on this machine, called as it is and placed as
        /// `add_artboard` places one; answers it. Its directory's files are
        /// copied on the runtime's writer.
        fn copy_artboard(
            from: PathBuf,
            from_design: String,
            artboard: String,
            project: PathBuf,
            design: String,
            cell: Option<Cell>
        ) -> Result<Sheet, String>;
        /// Call the artboard `title`, trimmed; an empty title is refused.
        fn rename_artboard(project: PathBuf, design: String, artboard: String, title: String) -> Result<(), String>;
        /// Give the artboard exactly `note` as its speaker note.
        fn set_note(project: PathBuf, design: String, artboard: String, note: String) -> bool;
        /// Take the artboard out of the design, and its directory with its
        /// files.
        fn remove_artboard(project: PathBuf, design: String, artboard: String) -> Result<(), String>;
        /// Delete the design and its artboards' files.
        fn remove(project: PathBuf, design: String) -> bool;
        /// Read the revisions of the design's artboards now.
        fn load_revisions(project: PathBuf, design: String) -> bool;
        /// Read the project's designs again off disk, once the writes asked
        /// for before have landed: those `paths` under `.cydonia/` name, or
        /// every one for `None`. The artboards' revisions are read for each
        /// read of `shown`.
        fn reload(project: PathBuf, paths: Option<Vec<PathBuf>>, shown: Vec<String>);
    }
}

cupola::service! {
    /// The films of the projects a machine holds, their shots, and every
    /// write to them. A film is named by its id, a shot by its. A call on a
    /// film the project does not hold changes nothing, and answers `false` or
    /// a refusal. A write over another writer's change on disk is made again
    /// on the film as disk holds it.
    pub service films {
        const NAME = "films";
        type Event = film::Event;
        type Snapshot = Vec<film::Shelf>;
        /// The films of the project at `project`, most recently written
        /// first. A directory not open is read as it is on disk.
        fn list(project: PathBuf) -> Result<Vec<film::Held>, String>;
        fn read(project: PathBuf, film: String) -> Option<film::Held>;
        fn create(project: PathBuf, title: String) -> Result<film::Held, String>;
        /// Make a film of its own that plays what `film` does, titled `title`
        /// and `size`, one of [`Viewport::FILMS`].
        fn copy(project: PathBuf, film: String, title: String, size: Viewport) -> Result<film::Held, String>;
        fn rename(project: PathBuf, film: String, title: String) -> bool;
        /// Give the film exactly `labels`, normalised.
        fn label(project: PathBuf, film: String, labels: Vec<String>) -> bool;
        fn archive(project: PathBuf, film: String, archived: bool) -> bool;
        /// Make the film `size`; any but [`Viewport::FILMS`] is refused. Its
        /// shots stay laid out for the size they were made at.
        fn set_size(project: PathBuf, film: String, size: Viewport) -> bool;
        /// Add a shot with no page, its directory made now, at place `at` of
        /// the order or last; answers it.
        fn add_shot(project: PathBuf, film: String, shot: NewShot, at: Option<usize>) -> Result<Shot, String>;
        fn change_shot(project: PathBuf, film: String, shot: String, change: ShotChange) -> Result<(), String>;
        /// Put the shot at place `to` of the order, or last where that is
        /// past the end.
        fn move_shot(project: PathBuf, film: String, shot: String, to: usize) -> Result<(), String>;
        /// Start another take of the shot, with the files of the one that
        /// plays; answers the shot. One already started is gone on with, and
        /// is ready no more.
        fn remake_shot(project: PathBuf, film: String, shot: String) -> Result<Shot, String>;
        /// The shot's next take is ready to be chosen; `note` says what is
        /// different in it.
        fn offer_take(project: PathBuf, film: String, shot: String, note: String) -> Result<(), String>;
        /// Settle the shot's next take `take`: play it from now on, with
        /// `new`, or keep the one before. The other's files are deleted.
        fn choose_take(project: PathBuf, film: String, shot: String, take: String, new: bool) -> Result<(), String>;
        /// Give the shot exactly `captions`.
        fn set_captions(project: PathBuf, film: String, shot: String, captions: Vec<NewCaption>) -> Result<(), String>;
        /// Have a caption say `words`, or take it out where they are empty.
        fn word_caption(project: PathBuf, film: String, caption: String, words: String) -> bool;
        /// Add `sound`, whose file is in the film's sounds already, under an
        /// id of its own; answers it.
        fn add_sound(project: PathBuf, film: String, sound: Sound) -> Result<Sound, String>;
        fn change_sound(project: PathBuf, film: String, sound: String, change: SoundChange) -> Result<(), String>;
        /// Take a sound out of the film. Its file stays.
        fn remove_sound(project: PathBuf, film: String, sound: String) -> bool;
        /// Delete a file brought into the film, by its name, and take out the
        /// sounds that play it. The copies its shots load stay. Refused where
        /// [`Film::files`](artifact::film::Film::files), as last read, does
        /// not list it.
        fn remove_file(project: PathBuf, film: String, file: String) -> Result<(), String>;
        /// Take the shot out of the film with its captions and its sounds,
        /// and its directory with its files.
        fn remove_shot(project: PathBuf, film: String, shot: String) -> Result<(), String>;
        /// Delete the film and its shots' files.
        fn remove(project: PathBuf, film: String) -> bool;
        /// Read the revisions of the shots' pages, and the files brought into
        /// the film, now.
        fn load_revisions(project: PathBuf, film: String) -> bool;
        /// Read the project's films again off disk, once the writes asked for
        /// before have landed: those `paths` under `.cydonia/` name, or every
        /// one for `None`. The revisions of the pages are read for each read
        /// of `shown`.
        fn reload(project: PathBuf, paths: Option<Vec<PathBuf>>, shown: Vec<String>);
    }
}

cupola::service! {
    /// The articles of the projects a machine holds, and every write to them:
    /// their markdown, comments, properties and covers. An article is named
    /// by its id. A call on an article the project does not hold changes
    /// nothing, and answers `false` or a refusal.
    ///
    /// One window holds an article open at a time, and sends the runtime each
    /// edit its document makes, numbered by revision. The runtime keeps its
    /// copy in step and writes the file once edits pause. Another writer's
    /// change to the markdown is the window's to make in its document: an
    /// agent's arrives through [`editors`], one on disk as
    /// [`article::Event::Edited`].
    pub service articles {
        const NAME = "articles";
        type Event = article::Event;
        type Snapshot = Vec<article::Shelf>;
        /// The articles of the project at `project`, most recently written
        /// first. A directory not open is read as it is on disk.
        fn list(project: PathBuf) -> Result<Vec<article::Held>, String>;
        /// The markdown, as the window holding it open last sent it, else as
        /// it is on disk.
        fn read(project: PathBuf, article: String) -> Result<String, String>;
        /// The markdown, as `read` answers it, read on the runtime's writer
        /// after the writes asked for before; answers later with the
        /// [`article::Event::Fetched`] carrying `ticket`.
        fn fetch(project: PathBuf, article: String, ticket: u64);
        /// Make an article holding `markdown`, called `title`.
        fn create(project: PathBuf, title: String, markdown: String) -> Result<article::Held, String>;
        /// Hold the article open in a window, its markdown `markdown` at
        /// `revision`, in place of any copy held before. `fetched` is the
        /// markdown a `fetch` answered that the window's document was made
        /// of, `None` where `markdown` is the window's own. Where no copy was
        /// held and disk no longer holds `fetched`, the change since arrives
        /// as another writer's: [`article::Event::Edited`], or `Diverged`.
        fn open(
            project: PathBuf,
            article: String,
            revision: u64,
            markdown: String,
            fetched: Option<String>
        ) -> bool;
        /// Make `edits`, which the window's document made at `revision`, in
        /// order, each in the text the one before it left. `false`, with
        /// nothing made, where the copy is at another revision or the article
        /// is not held open: the window opens it again.
        fn edit(project: PathBuf, article: String, revision: u64, edits: Vec<article::Edit>) -> bool;
        /// Let the article go, once its edits are written.
        fn close(project: PathBuf, article: String);
        /// Write the article's comments, their ranges into the markdown the
        /// window holding it open last sent. Comments filed since by another
        /// writer are kept.
        fn save_comments(project: PathBuf, article: String, comments: Comments) -> bool;
        /// File `note` against the one occurrence of `quote`; answers the
        /// comment's id. `turn` links back to the turn that filed it.
        fn comment(
            project: PathBuf,
            article: String,
            quote: String,
            note: String,
            turn: Option<String>
        ) -> Result<u64, String>;
        fn rename(project: PathBuf, article: String, title: String) -> bool;
        /// Give the article exactly `labels`, normalised.
        fn label(project: PathBuf, article: String, labels: Vec<String>) -> bool;
        fn archive(project: PathBuf, article: String, archived: bool) -> bool;
        /// `None` takes the key out of the file.
        fn set_full_width(project: PathBuf, article: String, wide: Option<bool>) -> bool;
        /// `None` takes the key out of the file.
        fn set_comment_display(
            project: PathBuf,
            article: String,
            display: Option<CommentDisplay>
        ) -> bool;
        /// Put `cover` over the article in place of the one it has, or take
        /// that off for `None`, on the runtime's writer after the writes
        /// asked for before; answered with [`article::Event::Covered`].
        /// `false`, with nothing asked, where the project does not hold it.
        fn set_cover(project: PathBuf, article: String, cover: Option<Cover>) -> bool;
        /// Carry the article, with its files and its sessions, to the project
        /// at `to` on the runtime's writer, once its edits are written;
        /// answered with [`article::Event::Moved`]. `false`, with nothing
        /// asked, where the project does not hold it, `to` is no directory or
        /// a move of it is not yet answered. A copy held open stays open and
        /// takes every call meanwhile; a write asked for after the move lands
        /// where the article went. Once answered, the copy is held under the
        /// id the article has in `to`, and still answers to the one it had.
        fn move_to(project: PathBuf, article: String, to: PathBuf) -> bool;
        /// Delete the article, its files and its sessions.
        fn remove(project: PathBuf, article: String) -> bool;
        /// Read the project's articles again off disk, once the writes asked
        /// for before have landed.
        fn reload(project: PathBuf);
    }
}

cupola::service! {
    /// The browser tabs of a window's projects, and the pages of its apps. A
    /// window answers it; the runtime calls it.
    pub service browser {
        const NAME = "browser";
        type Event = ();
        type Snapshot = ();
        /// Do `act` in browser tab `tab` of the project at `project`: the
        /// project's front tab where `tab` is `None`, or a new one for
        /// [`Act::Open`].
        fn act(project: PathBuf, tab: Option<u64>, act: Act) -> Result<Page, String>;
        /// Do `act` in the app page [`Act::Tabs`] lists as `page` for the
        /// project at `project`.
        fn app(project: PathBuf, page: u64, act: Act) -> Result<Page, String>;
    }
}

cupola::service! {
    /// The live pages of a window's canvases and designs. A window answers
    /// it; the runtime calls it.
    pub service artboards {
        const NAME = "artboards";
        type Event = ();
        type Snapshot = ();
        /// Do `act` on `artboard` of the project at `project`.
        fn act(project: PathBuf, artboard: Artboard, act: Act) -> Result<Page, String>;
    }
}

cupola::service! {
    /// Pictures of films, drawn by a window. A window answers it; the runtime
    /// calls it.
    pub service frames {
        const NAME = "frames";
        type Event = ();
        type Snapshot = ();
        /// Film `film` of the project at `project` as it shows at each of
        /// `at`, in milliseconds: one picture for one, else a sheet of them,
        /// left to right and top to bottom. With `trying`, as it would with
        /// that shot's next take playing. Refused past
        /// [`window::MAX_FRAMES`].
        fn draw(project: PathBuf, film: String, trying: Option<String>, at: Vec<u32>) -> Result<Page, String>;
    }
}

cupola::service! {
    /// The articles a window holds open. A window answers it; the runtime
    /// calls it.
    pub service editors {
        const NAME = "editors";
        type Event = ();
        type Snapshot = ();
        /// Make `change` in the document of article `article` of the project
        /// at `project`, as an edit of its own: undone like one typed.
        fn edit(project: PathBuf, article: String, change: article::Change) -> Result<(), String>;
    }
}

cupola::service! {
    /// The terminals a window runs sessions in. A window answers it; the
    /// runtime calls it.
    pub service terminals {
        const NAME = "terminals";
        type Event = ();
        type Snapshot = ();
        /// Run terminal session `session` in the session's directory, as
        /// `launch` says. How its process stands comes back through
        /// [`sessions`]' `terminal`. The window ends the process when the
        /// session is archived or let go.
        fn start(session: u64, launch: Option<Interactive>);
    }
}

cupola::service! {
    /// What a window has in front of its user. A window answers it; the
    /// runtime calls it.
    pub service focus {
        const NAME = "focus";
        type Event = ();
        type Snapshot = ();
        /// The entries on screen, in the order the window lays them out.
        /// Empty when the window is on a chat, or has nothing open.
        fn shown() -> Vec<Shown>;
        /// The app pages a prompt of session `session` is sent with, of those
        /// that said what they show: the ones on screen in a tab of their own,
        /// and the latest in the session.
        fn pages(session: u64) -> Vec<Viewed>;
        /// What the user has selected in the entries on screen, of the
        /// machine that asks.
        fn selected() -> Vec<Selected>;
        /// Bring the project at `project` to the front, opening it where it
        /// is not open.
        fn front(project: PathBuf);
    }
}

cupola::service! {
    /// The MCP servers of the computer a window runs on, which its user alone
    /// adds to. A window answers it to its own computer's runtime; the runtime
    /// calls it.
    pub service servers {
        const NAME = "servers";
        type Event = ();
        type Snapshot = ();
        /// Ask the user whether to add the server at `url` under `name`,
        /// suggested by the agent called `by`. Answered once they are asked;
        /// refused where they are being asked something else.
        fn suggest(name: String, url: String, by: String) -> Result<(), String>;
    }
}

cupola::service! {
    /// The controllers attached to a machine. A controller answers the
    /// window services it attached serving over the connection it attached
    /// on, and is detached when that connection ends. A window service's call
    /// goes to the controller serving it that was active most recently.
    pub service windows {
        const NAME = "windows";
        type Event = ();
        type Snapshot = ();
        /// Attach as the most recently active controller, serving `serves`;
        /// answers its id.
        fn attach(serves: Vec<Served>) -> u64;
        /// Make the controller the most recently active: its window is the
        /// one in front.
        fn activate(controller: u64);
        fn detach(controller: u64);
    }
}

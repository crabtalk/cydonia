//! Cydonia's contract with a machine: the services its runtime answers, and
//! the state and events they carry. Builds without the runtime, a store or an
//! async runtime, so any client of a machine can link it.

use agent::{Agent, Interactive};
use artifact::{
    kind::Kind,
    session::{record::Record, summary::Summary},
    table::{
        ColType, Column, ColumnFormat, Table,
        rows::{self, Edit, Revision, Rows},
    },
};
use choices::{Choices, Offers};
use cydonia_acp_proto::SessionConfigOptionValue;
use project::Project;
use serde_json::{Map, Value};
use session::{Change, Opening, Settled, State};
use std::path::PathBuf;
use table::{Listing, Sort};
use window::{Act, Artboard, Page, Shown, Started};

/// The protocol version a client and a machine exchange when one attaches.
/// Any change to a service's requests, responses, events or snapshot changes
/// it.
pub const VERSION: u32 = 5;

pub mod agent;
pub mod choices;
pub mod project;
pub mod session;
pub mod table;
pub mod window;

cupola::service! {
    /// The sessions a machine runs and the agents they talk to.
    pub service sessions {
        const NAME = "sessions";
        type Event = Change;
        type Snapshot = Vec<State>;
        /// Open a session; answers its id. One shown in the transcript is
        /// filed and gets an agent at once; a terminal run is started through
        /// [`terminals`], refused where no window serves it.
        fn open(opening: Opening) -> u64;
        /// Hold a filed session, idle. Its transcript is read when the record
        /// is given, and left on disk otherwise.
        fn restore(
            cwd: PathBuf,
            entry: Agent,
            stored: Result<Record, Summary>,
            identity: Option<(String, Choices)>
        ) -> u64;
        /// A new session holding `source`'s turns before `before`.
        fn fork(source: u64, before: usize) -> Option<u64>;
        /// Let a session go, and its agent with it. Its file stays.
        fn remove(session: u64);
        /// Let a session go and delete its file and its choices, after every
        /// write already asked for.
        fn delete(session: u64);
        /// Run the session as `identity`, with its choices.
        fn adopt(session: u64, identity: String, preferences: Choices);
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
        /// The turn the session ended on, once nothing is in flight or queued.
        fn settled(session: u64) -> Option<Settled>;
        /// Cancel the turn in flight.
        fn cancel(session: u64);
        /// What the agent offers the session, and what it is on.
        fn offered(session: u64) -> Offers;
        /// Switch the agent's mode; answers whether the agent offers it.
        fn set_mode(session: u64, mode: String) -> bool;
        /// Set a config option; answers whether the agent offers it.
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
        fn label(session: u64, labels: Vec<String>);
        /// Point the session at the program it runs now.
        fn set_entry(session: u64, entry: Agent);
        /// Whether a terminal run's process failed.
        fn terminal(session: u64, failed: bool);
    }
}

cupola::service! {
    /// The projects a machine holds open: their stores, the numbers their
    /// entries are referred to by, and the labels those entries carry.
    pub service projects {
        const NAME = "projects";
        type Event = project::Event;
        type Snapshot = Vec<Project>;
        /// Open the project at `path`; answers it. A path to a directory
        /// already open answers that project and opens nothing.
        fn open_project(path: PathBuf) -> Project;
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
    }
}

cupola::service! {
    /// The tables of a machine's projects: their stores, their pages, every
    /// edit to them and their exports. A table is named by its key, its
    /// display name or its project reference (`#12`). Every write answers
    /// after it is committed and puts [`table::Event::Written`] in the
    /// outbox, or [`table::Event::Removed`] for `remove_table`. A project
    /// with no table database lists no tables and refuses every other call
    /// but `create_table`, which makes the database.
    pub service tables {
        const NAME = "tables";
        type Event = table::Event;
        type Snapshot = Vec<Listing>;
        /// The project's tables, last written first.
        fn list_tables(project: PathBuf) -> Result<Vec<Table>, String>;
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
        /// Run one read-only `SELECT`.
        fn query(project: PathBuf, sql: String) -> Result<Rows, String>;
        /// Give the table another display name; its key stays.
        fn rename_table(project: PathBuf, table: String, name: String) -> Result<Table, String>;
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
        /// Write the table as an `.xlsx` at `to`, ordered on `sort`.
        /// Answered later with [`table::Event::Exported`].
        fn export_table(project: PathBuf, table: String, sort: Option<Sort>, to: PathBuf);
    }
}

cupola::service! {
    /// The browser tabs of a window's projects. A window answers it; the
    /// runtime calls it.
    pub service browser {
        const NAME = "browser";
        type Event = ();
        type Snapshot = ();
        /// Do `act` in browser tab `tab` of the project at `project`: the
        /// project's front tab where `tab` is `None`, or a new one for
        /// [`Act::Open`].
        fn act(project: PathBuf, tab: Option<u64>, act: Act) -> Result<Page, String>;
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
    /// The terminals a window runs sessions in. A window answers it; the
    /// runtime calls it.
    pub service terminals {
        const NAME = "terminals";
        type Event = ();
        type Snapshot = ();
        /// Run terminal session `session` in the session's directory, as
        /// `launch` says. Whether its process fails comes back through
        /// [`sessions`]' `terminal`.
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
        /// Open a session on the agent named `agent` in the project at
        /// `project`, seeded with `message`, behind what the window shows.
        fn start(project: PathBuf, agent: String, message: String) -> Result<Started, String>;
        /// Bring the project at `project` to the front, opening it where it
        /// is not open.
        fn front(project: PathBuf);
    }
}

//! The tables of a machine's projects as the `tables` service
//! carries them, and the events that say one was written, removed, paged or
//! exported.

use artifact::table::{
    ColType, ColumnFormat, Table,
    rows::{Edit, Page, Revision, Row},
};
use serde::{Deserialize, Serialize};
use std::path::PathBuf;

/// The column a page's rows are ordered on.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Sort {
    pub column: String,
    pub descending: bool,
}

/// The tables of one open project, in the order the project lists them.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Listing {
    pub project: PathBuf,
    pub tables: Vec<Table>,
}

/// A write to one table, asked with `write_table`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum Write {
    /// Cells in one transaction. A `revision` other than the table's then
    /// refuses the whole batch.
    Cells {
        edits: Vec<Edit>,
        revision: Option<Revision>,
    },
    /// This many empty rows appended.
    AddRows(i64),
    /// Rows appended holding these values by column name, in one
    /// transaction.
    Insert(Vec<serde_json::Map<String, serde_json::Value>>),
    DeleteRows(Vec<i64>),
    /// `row` put after `after` or before `before`. A `revision` other than
    /// the table's then refuses it.
    MoveRow {
        row: i64,
        after: Option<i64>,
        before: Option<i64>,
        revision: Revision,
    },
    /// `column` added holding `kind`, or the column it names renamed or
    /// retyped.
    Column {
        column: String,
        kind: Option<ColType>,
        rename: Option<String>,
    },
    DeleteColumn(String),
    /// An option added to a select column, or `previous` renamed in it and
    /// in every cell holding it.
    Option {
        column: String,
        previous: Option<String>,
        name: String,
    },
    ColumnWidth {
        column: String,
        width: u32,
    },
    ColumnFormat {
        column: String,
        format: ColumnFormat,
    },
    /// `column` put after `after` or before `before`.
    MoveColumn {
        column: String,
        after: Option<String>,
        before: Option<String>,
    },
    /// The table's display name, trimmed.
    Rename(String),
    Archive(bool),
    /// A sheet added last, named this or `Sheet` and its number.
    AddSheet(Option<String>),
    RenameSheet {
        sheet: u32,
        name: String,
    },
    /// A copy of the sheet, its rows included, after it.
    DuplicateSheet(u32),
    /// The sheet and its rows deleted; never the table's last.
    DeleteSheet(u32),
    /// `sheet` put after `after` or before `before`.
    MoveSheet {
        sheet: u32,
        after: Option<u32>,
        before: Option<u32>,
    },
}

impl Write {
    /// The revision the write is refused at any other than; `None` for a
    /// write that carries none.
    pub fn revision_mut(&mut self) -> Option<&mut Revision> {
        match self {
            Self::Cells { revision, .. } => revision.as_mut(),
            Self::MoveRow { revision, .. } => Some(revision),
            _ => None,
        }
    }
}

/// What a write asked with `write_table` answers once it is committed.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Answer {
    pub ticket: u64,
    /// The store's revision just before the write, and just after it.
    pub from: Revision,
    pub to: Revision,
    /// The rows it added, in order.
    pub rows: Vec<i64>,
    /// The sheet it added.
    #[serde(default)]
    pub sheet: Option<u32>,
}

/// What a `tables` call changed, or what it asked for arriving.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum Event {
    /// Table `table.key` of `project` was made or written; `table` is it as it
    /// stands after. `answer` is set where the write was asked with
    /// `write_table`.
    Written {
        project: PathBuf,
        table: Table,
        answer: Option<Answer>,
    },
    /// The answer to `write_table` where the write failed.
    Refused {
        project: PathBuf,
        table: String,
        ticket: u64,
        error: String,
    },
    Removed {
        project: PathBuf,
        key: String,
    },
    /// The answer to `fetch_tables`: the tables, last written first.
    Listed {
        project: PathBuf,
        ticket: u64,
        tables: Result<Vec<Table>, String>,
    },
    /// The answer to `read`, echoing what it asked.
    Paged {
        project: PathBuf,
        table: String,
        ticket: u64,
        offset: i64,
        page: Result<Page, String>,
    },
    /// The answer to `export`.
    Exported {
        project: PathBuf,
        table: String,
        to: PathBuf,
        result: Result<(), String>,
    },
    /// The answer to `read_more`. `Ok(None)` means the revision changed.
    Continued {
        project: PathBuf,
        table: String,
        ticket: u64,
        rows: Result<Option<Vec<Row>>, String>,
    },
}

impl Event {
    /// The ticket of the call it answers; `None` for an event no call
    /// asked with a ticket.
    pub fn ticket(&self) -> Option<u64> {
        match self {
            Self::Listed { ticket, .. }
            | Self::Paged { ticket, .. }
            | Self::Continued { ticket, .. }
            | Self::Refused { ticket, .. } => Some(*ticket),
            Self::Written {
                answer: Some(answer),
                ..
            } => Some(answer.ticket),
            _ => None,
        }
    }
}

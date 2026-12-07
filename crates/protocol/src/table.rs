//! The tables of a machine's projects and apps as the `tables` service
//! carries them, and the events that say one was written, removed, paged or
//! exported.

use artifact::table::{Home, Table, rows::Page};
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

/// What a `tables` call changed, or what it asked for arriving.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum Event {
    /// Table `table.key` of `home` was made or written; `table` is it as it
    /// stands after.
    Written {
        home: Home,
        table: Table,
    },
    Removed {
        home: Home,
        key: String,
    },
    /// The answer to `read`, echoing what it asked.
    Paged {
        home: Home,
        table: String,
        ticket: u64,
        offset: i64,
        page: Result<Page, String>,
    },
    /// The answer to `export`.
    Exported {
        home: Home,
        table: String,
        to: PathBuf,
        result: Result<(), String>,
    },
}

impl Event {
    /// The ticket of the call it answers; `None` for every event but
    /// [`Event::Paged`].
    pub fn ticket(&self) -> Option<u64> {
        match self {
            Self::Paged { ticket, .. } => Some(*ticket),
            _ => None,
        }
    }
}

//! The tables of a machine's projects as the `tables` service carries them,
//! and the events that say one was written, removed, paged or exported.

use artifact::table::{Table, rows::Page};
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
    /// Table `table.key` of `project` was made or written; `table` is it as
    /// it stands after.
    Written {
        project: PathBuf,
        table: Table,
    },
    Removed {
        project: PathBuf,
        key: String,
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

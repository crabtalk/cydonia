//! What is in a table: a window of it, one row, and one cell to write.
//!
use crate::table::Column;
use serde::{Deserialize, Serialize};
use serde_json::Value;

/// A `SELECT`'s answer: the column names once, then the rows.
#[derive(Debug, PartialEq, Serialize, Deserialize)]
pub struct Rows {
    pub columns: Vec<String>,
    pub rows: Vec<Vec<Value>>,
}

/// A snapshot token is valid only for the Data connection that issued it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Revision {
    pub(crate) connection: u64,
    pub(crate) changes: u64,
    pub(crate) external: i64,
    pub(crate) schema: i64,
}

/// One window of a table, with everything a grid needs to draw it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Page {
    pub revision: Revision,
    pub key: String,
    pub name: String,
    pub columns: Vec<Column>,
    /// Rows in the whole table, not in this window — the scrollbar's length.
    pub total: i64,
    /// Where `rows` starts, echoed back so a window that arrives after the
    /// viewport moved on can be dropped rather than drawn in the wrong place.
    pub offset: i64,
    pub rows: Vec<Row>,
}

impl Page {
    pub fn continuation(&self) -> Option<Continuation> {
        Some(Continuation {
            revision: self.revision,
            offset: self.offset.max(0) + self.rows.len() as i64,
            rowid: self.rows.last()?.rowid,
        })
    }
}

/// Continues a read of the same table in the same order.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Continuation {
    pub(crate) revision: Revision,
    pub(crate) offset: i64,
    pub(crate) rowid: i64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Row {
    pub rowid: i64,
    /// In `columns` order.
    pub cells: Vec<Value>,
}

/// One cell to write. A pasted block and a single edit are the same thing at
/// different lengths, so there is one shape for both.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Edit {
    pub rowid: i64,
    pub column: String,
    pub value: Value,
}

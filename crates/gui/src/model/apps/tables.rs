//! An app's calls on its own tables, in the shapes `cydonia-guest` reads,
//! answered by the runtime's `tables` service.

use artifact::table::{ColType, Column, Home, Table};
use guest::wire::{self, Answer, Call};
use protocol::tables::Handler as _;
use runtime::Runtime;

pub trait TableCalls {
    /// Answer `call` on the tables at `home`.
    fn app_call(&mut self, home: Home, call: Call) -> Answer;
}

impl TableCalls for Runtime {
    fn app_call(&mut self, home: Home, call: Call) -> Answer {
        let answered = match call {
            Call::Tables => self
                .list_tables(home)
                .map(|tables| Answer::Tables(tables.iter().map(Wire::wire).collect())),
            Call::Query { sql } => self.query(home, sql).map(|rows| {
                Answer::Rows(wire::Rows {
                    columns: rows.columns,
                    rows: rows.rows,
                })
            }),
            Call::CreateTable { name, columns } => {
                let columns = columns
                    .into_iter()
                    .map(|column| Column {
                        name: column.name,
                        kind: column.kind.wire(),
                    })
                    .collect();
                self.create_table(home, name, None, columns)
                    .map(|table| Answer::Table(table.wire()))
            }
            Call::Insert { table, rows } => self.insert_rows(home, table, rows).map(Answer::Ids),
            Call::Delete {
                table,
                column,
                value,
            } => self
                .delete_where(home, table, column, value)
                .map(|()| Answer::Done),
            Call::Fetch(request) => {
                Err(format!("{} is a fetch, not a call on tables", request.url))
            }
        };
        answered.unwrap_or_else(Answer::Error)
    }
}

/// A store shape as an app reads it, and back.
trait Wire {
    type Other;

    fn wire(&self) -> Self::Other;
}

impl Wire for Table {
    type Other = wire::Table;

    fn wire(&self) -> wire::Table {
        wire::Table {
            key: self.key.clone(),
            name: self.name.clone(),
            number: self.number,
            columns: self
                .columns
                .iter()
                .map(|column| wire::Column {
                    name: column.name.clone(),
                    kind: column.kind.wire(),
                })
                .collect(),
            rows: self.rows,
        }
    }
}

impl Wire for ColType {
    type Other = wire::ColType;

    fn wire(&self) -> wire::ColType {
        match self {
            ColType::Text => wire::ColType::Text,
            ColType::Number => wire::ColType::Number,
            ColType::Date => wire::ColType::Date,
            ColType::Check => wire::ColType::Check,
            ColType::Url => wire::ColType::Url,
            ColType::Select => wire::ColType::Select,
            // An app reads an article column as its text.
            ColType::Article => wire::ColType::Text,
        }
    }
}

impl Wire for wire::ColType {
    type Other = ColType;

    fn wire(&self) -> ColType {
        match self {
            wire::ColType::Text => ColType::Text,
            wire::ColType::Number => ColType::Number,
            wire::ColType::Date => ColType::Date,
            wire::ColType::Check => ColType::Check,
            wire::ColType::Url => ColType::Url,
            wire::ColType::Select => ColType::Select,
        }
    }
}

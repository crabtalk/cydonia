//! A sheet's cells named by a [`Range`], resolved in its own order: its
//! columns in their saved order, its rows in its own.

use crate::table::{
    Range,
    rows::{Edit, Page, Row},
    store::sqlite::{self as data, Data, columns},
};
use anyhow::{Result, bail};
use serde_json::Value;

impl Data {
    /// The rows `range` spans on the sheet `table`, at most `limit` of them
    /// from its first, holding only its columns, in the sheet's own order. A
    /// range past its last row or column is refused.
    pub fn read_range(&self, table: &str, range: Range, limit: i64) -> Result<Page> {
        let key = self.resolve(table)?;
        let (columns, rows) = self.span(&key, range)?;
        let spanned = i64::from(rows.1 - rows.0) + 1;
        let page = self.read(&key, None, false, spanned.min(limit), i64::from(rows.0))?;
        let at: Vec<usize> = columns
            .iter()
            .filter_map(|name| page.columns.iter().position(|held| held.name == *name))
            .collect();
        Ok(Page {
            columns: at.iter().map(|&ix| page.columns[ix].clone()).collect(),
            rows: page
                .rows
                .into_iter()
                .map(|row| Row {
                    rowid: row.rowid,
                    cells: at.iter().map(|&ix| row.cells[ix].clone()).collect(),
                })
                .collect(),
            ..page
        })
    }

    /// Write `values`, rows of values in `range`'s shape, into the cells it
    /// names on the sheet `table`, in one transaction.
    pub fn write_range(&mut self, table: &str, range: Range, values: &[Vec<Value>]) -> Result<()> {
        let key = self.resolve(table)?;
        let (columns, rows) = self.span(&key, range)?;
        let tall = (rows.1 - rows.0 + 1) as usize;
        if values.len() != tall || values.iter().any(|row| row.len() != columns.len()) {
            bail!(
                "{range} holds {tall} rows of {} cells; values must have that shape",
                columns.len()
            );
        }
        let page = self.read(&key, None, false, tall as i64, i64::from(rows.0))?;
        let edits: Vec<Edit> = page
            .rows
            .iter()
            .zip(values)
            .flat_map(|(row, values)| {
                columns.iter().zip(values).map(|(column, value)| Edit {
                    rowid: row.rowid,
                    column: column.clone(),
                    value: value.clone(),
                })
            })
            .collect();
        self.write_cells(&key, &edits)
    }

    /// The column names, in their saved order, and the run of rows `range`
    /// names on the sheet `key`; a run it leaves open spans the sheet.
    fn span(&self, key: &str, range: Range) -> Result<(Vec<String>, (u32, u32))> {
        let held = data::columns_of(&self.reader, key)?;
        let layout = columns::layout(&self.reader, key)?;
        let names: Vec<String> = layout
            .order(&held)
            .into_iter()
            .map(|ix| held[ix].name.clone())
            .collect();
        let total: i64 = self.reader.query_row(
            &format!("SELECT count(*) FROM {}", crate::table::quote(key)),
            [],
            |row| row.get(0),
        )?;
        let (first, last) = range
            .columns
            .unwrap_or((0, names.len().saturating_sub(1) as u32));
        if names.is_empty() || last as usize >= names.len() {
            bail!(
                "{range} is past the sheet's last column, {}",
                Range::letter(names.len().saturating_sub(1) as u32)
            );
        }
        let rows = match range.rows {
            Some(rows) => rows,
            None if total == 0 => bail!("{range} names rows of a sheet that has none"),
            None => (0, (total - 1) as u32),
        };
        if i64::from(rows.1) >= total {
            bail!("{range} is past the sheet's last row, {total}");
        }
        Ok((names[first as usize..=last as usize].to_vec(), rows))
    }
}

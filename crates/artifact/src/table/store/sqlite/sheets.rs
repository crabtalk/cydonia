//! A table's sheets. Each is a table of its own in the store; the catalog
//! `_cydonia_table_sheets` holds their ids, names and order. A table with no
//! rows there is one sheet, id 1, named as the table is and stored under its
//! key.

use crate::table::{
    self, ColType, Sheet,
    store::sqlite::{self as data, Data, columns, identity::Identity, row_order},
};
use anyhow::{Result, anyhow, bail};
use rusqlite::{Connection, OptionalExtension as _, params};
use std::collections::HashSet;

/// The column a new sheet starts with.
const FIRST_COLUMN: &str = "Name";
/// What a new sheet is called, before its number.
const SHEET: &str = "Sheet";

/// The keys a sheet is stored under, but for those of a table's own. None
/// in a store written before sheets were.
pub(super) fn stored(db: &Connection) -> Result<HashSet<String>> {
    let catalog: bool = db.query_row(
        "SELECT EXISTS (SELECT 1 FROM sqlite_master WHERE type = 'table' AND name = ?1)",
        [Data::INTERNAL[3]],
        |row| row.get(0),
    )?;
    if !catalog {
        return Ok(HashSet::new());
    }
    let mut stmt =
        db.prepare("SELECT sheet_key FROM _cydonia_table_sheets WHERE sheet_key <> table_key")?;
    let keys = stmt
        .query_map([], |row| row.get(0))?
        .collect::<rusqlite::Result<HashSet<String>>>()?;
    Ok(keys)
}

/// Drop the table stored under `key`, and what the catalog keeps of it.
pub(super) fn drop_storage(db: &Connection, key: &str) -> Result<()> {
    db.execute_batch(&format!("DROP TABLE IF EXISTS {}", table::quote(key)))?;
    db.execute(
        "DELETE FROM _cydonia_table_columns WHERE table_key = ?1",
        [key],
    )?;
    db.execute(
        "DELETE FROM _cydonia_table_row_order WHERE table_key = ?1",
        [key],
    )?;
    Ok(())
}

impl Data {
    /// The keys a sheet is stored under in the store `db` opens, but for
    /// those of a table's own: never an entry.
    pub fn sheet_keys(db: &Connection) -> Result<HashSet<String>> {
        stored(db)
    }

    /// The table `key` is a sheet of, or `key` where it is a table's own.
    pub fn book(&self, key: &str) -> Result<String> {
        Ok(self
            .reader
            .query_row(
                "SELECT table_key FROM _cydonia_table_sheets WHERE sheet_key = ?1",
                [key],
                |row| row.get(0),
            )
            .optional()?
            .unwrap_or_else(|| key.to_owned()))
    }

    /// The sheets of the table `key`, in order.
    pub fn sheets(&self, key: &str) -> Result<Vec<Sheet>> {
        let held = self.catalog(key)?;
        let held = match held.is_empty() {
            true => {
                let name = self
                    .reader
                    .query_row("SELECT name FROM _tables WHERE key = ?1", [key], |row| {
                        row.get(0)
                    })
                    .unwrap_or_else(|_| key.to_owned());
                vec![(1, name, key.to_owned())]
            }
            false => held,
        };
        held.into_iter()
            .map(|(id, name, key)| {
                let columns = data::columns_of(&self.reader, &key)?;
                Ok(Sheet {
                    id,
                    name,
                    column_layout: columns::layout_offering_values(&self.reader, &key, &columns)?,
                    columns,
                    rows: self.reader.query_row(
                        &format!("SELECT count(*) FROM {}", table::quote(&key)),
                        [],
                        |row| row.get(0),
                    )?,
                    key,
                })
            })
            .collect()
    }

    /// Add a sheet to the table `table`, last, named `name` or `Sheet` and
    /// its number; answers its id.
    pub fn add_sheet(&mut self, table: &str, name: Option<&str>) -> Result<u32> {
        let book = self.book(&self.resolve(table)?)?;
        let held = self.materialize(&book)?;
        let id = held.iter().map(|(id, _, _)| *id).max().unwrap_or(0) + 1;
        let name = match name.map(str::trim).filter(|name| !name.is_empty()) {
            Some(name) => name.to_owned(),
            None => free_name(&held, id),
        };
        taken(&held, &name, None)?;
        let key = self.mint_key(&format!("{book} {name}"))?;
        let tx = self.writer.transaction()?;
        tx.execute_batch(&format!(
            "CREATE TABLE {} ({} {})",
            table::quote(&key),
            table::quote(FIRST_COLUMN),
            ColType::Text.sql()
        ))?;
        tx.execute(
            "INSERT INTO _cydonia_table_sheets (table_key, sheet_id, sheet_key, name, position) \
             VALUES (?1, ?2, ?3, ?4, ?5)",
            params![book, id, key, name, held.len() as i64],
        )?;
        tx.commit()?;
        Ok(id)
    }

    /// Rename the sheet `id` of the table `table`.
    pub fn rename_sheet(&mut self, table: &str, id: u32, name: &str) -> Result<()> {
        let book = self.book(&self.resolve(table)?)?;
        let name = name.trim();
        if name.is_empty() {
            bail!("a sheet needs a name");
        }
        let held = self.materialize(&book)?;
        if !held.iter().any(|(held, _, _)| *held == id) {
            bail!("{table} has no sheet {id}");
        }
        taken(&held, name, Some(id))?;
        self.writer.execute(
            "UPDATE _cydonia_table_sheets SET name = ?3 WHERE table_key = ?1 AND sheet_id = ?2",
            params![book, id, name],
        )?;
        Ok(())
    }

    /// Copy the sheet `id` of the table `table`, its columns, rows and their
    /// order, after it; answers the copy's id.
    pub fn duplicate_sheet(&mut self, table: &str, id: u32) -> Result<u32> {
        let book = self.book(&self.resolve(table)?)?;
        let held = self.materialize(&book)?;
        let Some((at, (_, name, source))) = held
            .iter()
            .enumerate()
            .find(|(_, (held, _, _))| *held == id)
            .map(|(at, sheet)| (at, sheet.clone()))
        else {
            bail!("{table} has no sheet {id}");
        };
        let copy = held.iter().map(|(id, _, _)| *id).max().unwrap_or(0) + 1;
        let mut name = format!("{name} copy");
        for n in 2.. {
            if taken(&held, &name, None).is_ok() {
                break;
            }
            name = format!("{} copy {n}", held[at].1);
        }
        let key = self.mint_key(&format!("{book} {name}"))?;
        let columns = data::columns_of(&self.reader, &source)?;
        let rowid = Identity::for_table(&self.reader, &source, None)?.0;
        let defs = columns
            .iter()
            .map(|column| format!("{} {}", table::quote(&column.name), column.kind.sql()))
            .collect::<Vec<_>>()
            .join(", ");
        let names = std::iter::once(rowid.to_owned())
            .chain(columns.iter().map(|column| table::quote(&column.name)))
            .collect::<Vec<_>>()
            .join(", ");
        let tx = self.writer.transaction()?;
        tx.execute_batch(&format!(
            "CREATE TABLE {copy_key} ({defs});
             INSERT INTO {copy_key} ({names}) SELECT {names} FROM {source_key};",
            copy_key = table::quote(&key),
            source_key = table::quote(&source),
        ))?;
        tx.execute(
            "INSERT INTO _cydonia_table_columns (table_key, column_name, display) \
             SELECT ?2, column_name, display FROM _cydonia_table_columns WHERE table_key = ?1",
            [&source, &key],
        )?;
        tx.execute(
            "INSERT INTO _cydonia_table_row_order (table_key, row_id, position) \
             SELECT ?2, row_id, position FROM _cydonia_table_row_order WHERE table_key = ?1",
            [&source, &key],
        )?;
        row_order::track_if_ordered(&tx, &key)?;
        tx.execute(
            "UPDATE _cydonia_table_sheets SET position = position + 1 \
             WHERE table_key = ?1 AND position > ?2",
            params![book, at as i64],
        )?;
        tx.execute(
            "INSERT INTO _cydonia_table_sheets (table_key, sheet_id, sheet_key, name, position) \
             VALUES (?1, ?2, ?3, ?4, ?5)",
            params![book, copy, key, name, at as i64 + 1],
        )?;
        tx.commit()?;
        Ok(copy)
    }

    /// Delete the sheet `id` of the table `table` and its rows. The last
    /// sheet is never deleted. Where the sheet is the one stored under the
    /// table's key, the first sheet left is stored there in its place.
    pub fn delete_sheet(&mut self, table: &str, id: u32) -> Result<()> {
        let book = self.book(&self.resolve(table)?)?;
        let held = self.materialize(&book)?;
        if held.len() < 2 {
            bail!("a table keeps one sheet at least");
        }
        let Some((_, _, key)) = held.iter().find(|(held, _, _)| *held == id).cloned() else {
            bail!("{table} has no sheet {id}");
        };
        let tx = self.writer.transaction()?;
        drop_storage(&tx, &key)?;
        tx.execute(
            "DELETE FROM _cydonia_table_sheets WHERE table_key = ?1 AND sheet_id = ?2",
            params![book, id],
        )?;
        if key == book {
            let (_, _, next) = held
                .iter()
                .find(|(held, _, _)| *held != id)
                .cloned()
                .ok_or_else(|| anyhow!("a table keeps one sheet at least"))?;
            row_order::drop_tracking(&tx, &next)?;
            tx.execute_batch(&format!(
                "ALTER TABLE {} RENAME TO {}",
                table::quote(&next),
                table::quote(&book)
            ))?;
            for catalog in ["_cydonia_table_columns", "_cydonia_table_row_order"] {
                tx.execute(
                    &format!("UPDATE {catalog} SET table_key = ?2 WHERE table_key = ?1"),
                    [&next, &book],
                )?;
            }
            tx.execute(
                "UPDATE _cydonia_table_sheets SET sheet_key = ?2 WHERE sheet_key = ?1",
                [&next, &book],
            )?;
            row_order::track_if_ordered(&tx, &book)?;
        }
        renumber(&tx, &book)?;
        tx.commit()?;
        Ok(())
    }

    /// Put the sheet `id` of the table `table` before `before`, or else
    /// after `after`.
    pub fn move_sheet(
        &mut self,
        table: &str,
        id: u32,
        after: Option<u32>,
        before: Option<u32>,
    ) -> Result<()> {
        let book = self.book(&self.resolve(table)?)?;
        let mut ids: Vec<u32> = self
            .materialize(&book)?
            .into_iter()
            .map(|(id, _, _)| id)
            .collect();
        let Some(from) = ids.iter().position(|&held| held == id) else {
            bail!("{table} has no sheet {id}");
        };
        ids.remove(from);
        let to = before
            .and_then(|before| ids.iter().position(|&held| held == before))
            .or_else(|| {
                after.and_then(|after| ids.iter().position(|&held| held == after).map(|at| at + 1))
            })
            .ok_or_else(|| anyhow!("{table} has no such sheet to move beside"))?;
        ids.insert(to, id);
        let tx = self.writer.transaction()?;
        for (position, id) in ids.into_iter().enumerate() {
            tx.execute(
                "UPDATE _cydonia_table_sheets SET position = ?3 WHERE table_key = ?1 AND sheet_id = ?2",
                params![book, id, position as i64],
            )?;
        }
        tx.commit()?;
        Ok(())
    }

    /// The sheets of the table `book`: the catalog's, or its own one.
    fn sheets_named(&self, book: &str) -> Result<Vec<(u32, String, String)>> {
        Ok(self
            .sheets(book)?
            .into_iter()
            .map(|sheet| (sheet.id, sheet.name, sheet.key))
            .collect())
    }

    /// What the catalog holds of the table `book`'s sheets, in order.
    fn catalog(&self, book: &str) -> Result<Vec<(u32, String, String)>> {
        let mut stmt = self.reader.prepare(
            "SELECT sheet_id, name, sheet_key FROM _cydonia_table_sheets \
             WHERE table_key = ?1 ORDER BY position, sheet_id",
        )?;
        let held = stmt
            .query_map([book], |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)))?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        Ok(held)
    }

    /// The table `book`'s sheets, its own one written into the catalog
    /// where the catalog holds none.
    fn materialize(&mut self, book: &str) -> Result<Vec<(u32, String, String)>> {
        let held = self.catalog(book)?;
        if !held.is_empty() {
            return Ok(held);
        }
        let own = self.sheets_named(book)?;
        for (position, (id, name, key)) in own.iter().enumerate() {
            self.writer.execute(
                "INSERT INTO _cydonia_table_sheets (table_key, sheet_id, sheet_key, name, position) \
                 VALUES (?1, ?2, ?3, ?4, ?5)",
                params![book, id, key, name, position as i64],
            )?;
        }
        Ok(own)
    }
}

/// `Sheet` and the first number from `id` no sheet in `held` is named with.
fn free_name(held: &[(u32, String, String)], id: u32) -> String {
    (id..)
        .map(|n| format!("{SHEET} {n}"))
        .find(|name| taken(held, name, None).is_ok())
        .unwrap_or_else(|| format!("{SHEET} {id}"))
}

/// Refuse `name` where a sheet in `held` but `except` has it.
fn taken(held: &[(u32, String, String)], name: &str, except: Option<u32>) -> Result<()> {
    if held
        .iter()
        .any(|(id, held, _)| Some(*id) != except && held.eq_ignore_ascii_case(name))
    {
        bail!("there is a sheet named {name} already");
    }
    Ok(())
}

/// Number the table `book`'s sheets' positions from 0, in order.
fn renumber(db: &Connection, book: &str) -> Result<()> {
    let ids = db
        .prepare(
            "SELECT sheet_id FROM _cydonia_table_sheets WHERE table_key = ?1 \
             ORDER BY position, sheet_id",
        )?
        .query_map([book], |row| row.get::<_, u32>(0))?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    for (position, id) in ids.into_iter().enumerate() {
        db.execute(
            "UPDATE _cydonia_table_sheets SET position = ?3 WHERE table_key = ?1 AND sheet_id = ?2",
            params![book, id, position as i64],
        )?;
    }
    Ok(())
}

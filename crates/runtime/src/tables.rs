//! The tables of the projects the runtime serves: one store per project, opened
//! on first use, and the tables thread, which reads the pages asked for with
//! `read_page`, makes the writes asked for with `write_table`, writes exports
//! and answers the MCP tools' reads.
//!
//! Each write puts its [`Event`] in the outbox. What the tables thread
//! answers waits for [`Runtime::poll`], and [`Runtime::waker`] is notified
//! when it arrives.

use crate::Runtime;
use artifact::table::{
    ColType, Column, ColumnFormat, NotARange, Range, Table,
    rows::{Continuation, Edit, Page, Revision, Row, Rows},
    store::Data,
};
use mcp::rail::TableCall;
use protocol::{
    table::{Answer, Event, Listing, Sort, Write},
    tables::{self, Handler},
};
use serde_json::{Map, Value};
use std::{
    collections::HashMap,
    path::{Path, PathBuf},
    sync::{Arc, Mutex, MutexGuard, PoisonError},
};

const NO_DATABASE: &str = "there is no table database here";

/// One project's table database. A call on it waits for any other in
/// flight, on whichever thread.
#[derive(Clone)]
pub(crate) struct Store(Arc<Mutex<Data>>);

/// What a [`Write`] made: the table, or the sheet it wrote, as it stands
/// after, the store's revision just before and just after, and the rows or
/// the sheet it added.
struct Made {
    table: Table,
    from: Revision,
    to: Revision,
    rows: Vec<i64>,
    /// The sheet it added.
    sheet: Option<u32>,
}

impl Store {
    fn lock(&self) -> MutexGuard<'_, Data> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Make `write` on table `table` by its key, and mark the table written.
    fn write(&self, table: &str, write: Write) -> Result<Made, String> {
        let failed = |error: anyhow::Error| error.to_string();
        let mut data = self.lock();
        let from = data.revision().map_err(failed)?;
        let key = data.resolve(table).map_err(failed)?;
        let book = data.book(&key).map_err(failed)?;
        let mut sheet = None;
        let sheets = matches!(
            write,
            Write::AddSheet(_)
                | Write::RenameSheet { .. }
                | Write::DuplicateSheet(_)
                | Write::DeleteSheet(_)
                | Write::MoveSheet { .. }
        );
        let rows = match write {
            Write::Cells { edits, revision } => data
                .write_cells_at(&key, &edits, revision)
                .map(|()| Vec::new()),
            Write::AddRows(count) => data.add_rows(&key, count),
            Write::Insert(rows) => data.insert(&key, &rows),
            Write::DeleteRows(rowids) => data.delete_rows(&key, &rowids).map(|()| Vec::new()),
            Write::MoveRow {
                row,
                after,
                before,
                revision,
            } => data
                .move_row(&key, row, after, before, revision)
                .map(|()| Vec::new()),
            Write::Column {
                column,
                kind,
                rename,
            } => data
                .write_column(&key, &column, kind, rename.as_deref())
                .map(|_| Vec::new()),
            Write::DeleteColumn(column) => data.drop_column(&key, &column).map(|_| Vec::new()),
            Write::Option {
                column,
                previous,
                name,
            } => data
                .write_option(&key, &column, previous.as_deref(), &name)
                .map(|()| Vec::new()),
            Write::ColumnWidth { column, width } => data
                .set_column_width(&key, &column, width)
                .map(|()| Vec::new()),
            Write::ColumnFormat { column, format } => data
                .set_column_format(&key, &column, format)
                .map(|()| Vec::new()),
            Write::MoveColumn {
                column,
                after,
                before,
            } => data
                .move_column(&key, &column, after.as_deref(), before.as_deref())
                .map(|()| Vec::new()),
            Write::Rename(name) => data
                .update(&key, Some(name.trim()), None)
                .map(|_| Vec::new()),
            Write::Archive(archived) => data.archive(&key, archived).map(|()| Vec::new()),
            Write::AddSheet(name) => data.add_sheet(&book, name.as_deref()).map(|id| {
                sheet = Some(id);
                Vec::new()
            }),
            Write::RenameSheet { sheet, name } => {
                data.rename_sheet(&book, sheet, &name).map(|()| Vec::new())
            }
            Write::DuplicateSheet(id) => data.duplicate_sheet(&book, id).map(|id| {
                sheet = Some(id);
                Vec::new()
            }),
            Write::DeleteSheet(id) => data.delete_sheet(&book, id).map(|()| Vec::new()),
            Write::MoveSheet {
                sheet,
                after,
                before,
            } => data
                .move_sheet(&book, sheet, after, before)
                .map(|()| Vec::new()),
        }
        .map_err(failed)?;
        data.touch(&book).map_err(failed)?;
        Ok(Made {
            table: data
                .table(if sheets { &book } else { &key })
                .map_err(failed)?,
            to: data.revision().map_err(failed)?,
            from,
            rows,
            sheet,
        })
    }

    fn page(
        &self,
        table: &str,
        sort: Option<&Sort>,
        offset: i64,
        limit: i64,
    ) -> Result<Page, String> {
        self.lock()
            .read(
                table,
                sort.map(|sort| sort.column.as_str()),
                sort.is_some_and(|sort| sort.descending),
                limit,
                offset,
            )
            .map_err(|error| error.to_string())
    }

    fn read_more(
        &self,
        table: &str,
        sort: Option<&Sort>,
        after: Continuation,
        limit: i64,
    ) -> Result<Option<Vec<Row>>, String> {
        self.lock()
            .read_more(
                table,
                sort.map(|sort| sort.column.as_str()),
                sort.is_some_and(|sort| sort.descending),
                limit,
                after,
            )
            .map_err(|error| error.to_string())
    }

    fn read_range(&self, table: &str, range: &str, limit: i64) -> Result<Page, String> {
        let range: Range = range
            .parse()
            .map_err(|error: NotARange| error.to_string())?;
        self.lock()
            .read_range(table, range, limit)
            .map_err(|error| error.to_string())
    }

    fn query(&self, sql: &str) -> Result<Rows, String> {
        self.lock().query(sql).map_err(|error| error.to_string())
    }

    fn list(&self) -> Result<Vec<Table>, String> {
        self.lock().list().map_err(|error| error.to_string())
    }
}

/// The stores open, by their project.
#[derive(Default)]
pub(crate) struct Stores(Mutex<HashMap<PathBuf, Store>>);

impl Stores {
    fn held(&self) -> MutexGuard<'_, HashMap<PathBuf, Store>> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Let the store of the project at `project` go.
    pub(crate) fn forget(&self, project: &Path) {
        self.held().remove(project);
    }
}

impl Runtime {
    /// `project`, by the open project's path where it names one.
    fn table_project(&self, project: PathBuf) -> PathBuf {
        match self.open_ix(&project) {
            Some(ix) => self.projects[ix].project.path.clone(),
            None => project,
        }
    }

    /// The store at `project`, made where `create` is set. `None` where there
    /// is no table database and none is made.
    fn table_store(&self, project: &Path, create: bool) -> Result<Option<Store>, String> {
        let mut held = self.tables.held();
        if let Some(store) = held.get(project) {
            return Ok(Some(store.clone()));
        }
        let data = match create {
            true => Data::open(project).map_err(|error| error.to_string())?,
            false => match Data::attach(project) {
                Some(data) => data,
                None => return Ok(None),
            },
        };
        let store = Store(Arc::new(Mutex::new(data)));
        held.insert(project.to_path_buf(), store.clone());
        Ok(Some(store))
    }

    fn existing_store(&self, project: &Path) -> Result<Store, String> {
        self.table_store(project, false)?
            .ok_or_else(|| NO_DATABASE.to_owned())
    }

    /// Block until the tables thread has run everything asked of it so far.
    /// What it answered waits for [`Runtime::poll`].
    pub fn settle_tables(&self) {
        self.tables_thread.settle();
    }

    /// Put what the tables thread answered in the outbox.
    pub(crate) fn take_paged(&mut self) {
        self.outbox.tables.extend(self.paged.take());
    }

    /// Run `edit` on table `table` by its key, mark the table written and
    /// say so.
    fn edit_table<T>(
        &mut self,
        project: PathBuf,
        table: &str,
        edit: impl FnOnce(&mut Data, &str) -> anyhow::Result<T>,
    ) -> Result<T, String> {
        let project = self.table_project(project);
        let store = self.existing_store(&project)?;
        let mut data = store.lock();
        let key = data.resolve(table).map_err(|error| error.to_string())?;
        let value = edit(&mut data, &key).map_err(|error| error.to_string())?;
        let touched = data.book(&key).and_then(|book| data.touch(&book));
        let record = data.table(&key);
        drop(data);
        if let Ok(table) = record {
            self.outbox.tables.push(Event::Written {
                project,
                table,
                answer: None,
            });
        }
        touched.map_err(|error| error.to_string())?;
        Ok(value)
    }

    /// The id of the sheet `sheet`, by its id or its name, of the table
    /// `table`.
    fn sheet_id(&mut self, project: PathBuf, table: &str, sheet: &str) -> Result<u32, String> {
        self.read_table(project, table.to_owned())?
            .sheet(Some(sheet))
            .map(|sheet| sheet.id)
            .ok_or_else(|| format!("{table} has no sheet {sheet}"))
    }

    /// Make `write` on table `table` now, and say so.
    fn write_now(&mut self, project: PathBuf, table: &str, write: Write) -> Result<Made, String> {
        let project = self.table_project(project);
        let made = self.existing_store(&project)?.write(table, write)?;
        self.outbox.tables.push(Event::Written {
            project,
            table: made.table.clone(),
            answer: None,
        });
        Ok(made)
    }

    /// Answer a table call of the MCP tools: reads on the tables thread,
    /// writes here.
    pub(crate) fn answer_table(&mut self, call: TableCall) {
        let TableCall { request, reply } = call;
        let read: Box<dyn FnOnce() -> tables::Response + Send> = match request {
            tables::Request::page {
                project,
                table,
                sort,
                offset,
                limit,
            } => {
                let store = self.existing_store(&self.table_project(project));
                Box::new(move || {
                    tables::Response::page(
                        store.and_then(|store| store.page(&table, sort.as_ref(), offset, limit)),
                    )
                })
            }
            tables::Request::read_range {
                project,
                table,
                range,
                limit,
            } => {
                let store = self.existing_store(&self.table_project(project));
                Box::new(move || {
                    tables::Response::read_range(
                        store.and_then(|store| store.read_range(&table, &range, limit)),
                    )
                })
            }
            tables::Request::query { project, sql } => {
                let store = self.existing_store(&self.table_project(project));
                Box::new(move || tables::Response::query(store.and_then(|store| store.query(&sql))))
            }
            tables::Request::list_tables { project } => {
                let store = self.table_store(&self.table_project(project), false);
                Box::new(move || {
                    tables::Response::list_tables(store.and_then(|store| {
                        store.map_or_else(|| Ok(Vec::new()), |store| store.list())
                    }))
                })
            }
            request => {
                let _ = reply.send(tables::dispatch(self, request));
                return;
            }
        };
        self.tables_thread.queue(move || {
            let _ = reply.send(read());
        });
    }
}

impl Handler for Runtime {
    fn list_tables(&mut self, project: PathBuf) -> Result<Vec<Table>, String> {
        match self.table_store(&self.table_project(project), false)? {
            Some(store) => store.list(),
            None => Ok(Vec::new()),
        }
    }

    fn read_table(&mut self, project: PathBuf, table: String) -> Result<Table, String> {
        let store = self.existing_store(&self.table_project(project))?;
        let data = store.lock();
        data.resolve(&table)
            .and_then(|key| data.book(&key))
            .and_then(|book| data.table(&book))
            .map_err(|error| error.to_string())
    }

    fn create_table(
        &mut self,
        project: PathBuf,
        name: String,
        key: Option<String>,
        columns: Vec<Column>,
    ) -> Result<Table, String> {
        let project = self.table_project(project);
        let store = self
            .table_store(&project, true)?
            .ok_or_else(|| NO_DATABASE.to_owned())?;
        let table = store
            .lock()
            .create(&name, key.as_deref(), &columns, None)
            .map_err(|error| error.to_string())?;
        self.outbox.tables.push(Event::Written {
            project,
            table: table.clone(),
            answer: None,
        });
        Ok(table)
    }

    fn read_page(
        &mut self,
        project: PathBuf,
        table: String,
        sort: Option<Sort>,
        offset: i64,
        limit: i64,
        ticket: u64,
    ) {
        let project = self.table_project(project);
        let store = self.existing_store(&project);
        self.paged.answer_on(&self.tables_thread, move || {
            let page = store.and_then(|store| store.page(&table, sort.as_ref(), offset, limit));
            Event::Paged {
                project,
                table,
                ticket,
                offset,
                page,
            }
        });
    }

    fn read_more(
        &mut self,
        project: PathBuf,
        table: String,
        sort: Option<Sort>,
        after: Continuation,
        limit: i64,
        ticket: u64,
    ) {
        let project = self.table_project(project);
        let store = self.existing_store(&project);
        self.paged.answer_on(&self.tables_thread, move || {
            let rows = store.and_then(|store| store.read_more(&table, sort.as_ref(), after, limit));
            Event::Continued {
                project,
                table,
                ticket,
                rows,
            }
        });
    }

    fn page(
        &mut self,
        project: PathBuf,
        table: String,
        sort: Option<Sort>,
        offset: i64,
        limit: i64,
    ) -> Result<Page, String> {
        self.existing_store(&self.table_project(project))?.page(
            &table,
            sort.as_ref(),
            offset,
            limit,
        )
    }

    fn read_range(
        &mut self,
        project: PathBuf,
        table: String,
        range: String,
        limit: i64,
    ) -> Result<Page, String> {
        self.existing_store(&self.table_project(project))?
            .read_range(&table, &range, limit)
    }

    fn write_range(
        &mut self,
        project: PathBuf,
        table: String,
        range: String,
        values: Vec<Vec<Value>>,
    ) -> Result<(), String> {
        let range: Range = range
            .parse()
            .map_err(|error: NotARange| error.to_string())?;
        self.edit_table(project, &table, |data, key| {
            data.write_range(key, range, &values)
        })
    }

    fn query(&mut self, project: PathBuf, sql: String) -> Result<Rows, String> {
        self.existing_store(&self.table_project(project))?
            .query(&sql)
    }

    fn rename_table(
        &mut self,
        project: PathBuf,
        table: String,
        name: String,
    ) -> Result<Table, String> {
        self.write_now(project, &table, Write::Rename(name))
            .map(|made| made.table)
    }

    fn add_sheet(
        &mut self,
        project: PathBuf,
        table: String,
        name: Option<String>,
    ) -> Result<Table, String> {
        self.write_now(project, &table, Write::AddSheet(name))
            .map(|made| made.table)
    }

    fn rename_sheet(
        &mut self,
        project: PathBuf,
        table: String,
        sheet: String,
        name: String,
    ) -> Result<Table, String> {
        let sheet = self.sheet_id(project.clone(), &table, &sheet)?;
        self.write_now(project, &table, Write::RenameSheet { sheet, name })
            .map(|made| made.table)
    }

    fn delete_sheet(
        &mut self,
        project: PathBuf,
        table: String,
        sheet: String,
    ) -> Result<Table, String> {
        let sheet = self.sheet_id(project.clone(), &table, &sheet)?;
        self.write_now(project, &table, Write::DeleteSheet(sheet))
            .map(|made| made.table)
    }

    fn archive_table(
        &mut self,
        project: PathBuf,
        table: String,
        archived: bool,
    ) -> Result<(), String> {
        self.write_now(project, &table, Write::Archive(archived))
            .map(|_| ())
    }

    fn remove_table(&mut self, project: PathBuf, table: String) -> Result<String, String> {
        let project = self.table_project(project);
        let store = self.existing_store(&project)?;
        let mut data = store.lock();
        let key = data.resolve(&table).map_err(|error| error.to_string())?;
        data.remove(&key).map_err(|error| error.to_string())?;
        drop(data);
        self.outbox.tables.push(Event::Removed {
            project,
            key: key.clone(),
        });
        Ok(key)
    }

    fn write_cells(
        &mut self,
        project: PathBuf,
        table: String,
        edits: Vec<Edit>,
        revision: Option<Revision>,
    ) -> Result<(), String> {
        self.write_now(project, &table, Write::Cells { edits, revision })
            .map(|_| ())
    }

    fn insert_rows(
        &mut self,
        project: PathBuf,
        table: String,
        rows: Vec<Map<String, Value>>,
    ) -> Result<Vec<i64>, String> {
        self.write_now(project, &table, Write::Insert(rows))
            .map(|made| made.rows)
    }

    fn add_rows(
        &mut self,
        project: PathBuf,
        table: String,
        count: i64,
    ) -> Result<Vec<i64>, String> {
        self.write_now(project, &table, Write::AddRows(count))
            .map(|made| made.rows)
    }

    fn delete_rows(
        &mut self,
        project: PathBuf,
        table: String,
        rowids: Vec<i64>,
    ) -> Result<(), String> {
        self.write_now(project, &table, Write::DeleteRows(rowids))
            .map(|_| ())
    }

    fn move_row(
        &mut self,
        project: PathBuf,
        table: String,
        row: i64,
        after: Option<i64>,
        before: Option<i64>,
        revision: Revision,
    ) -> Result<(), String> {
        let write = Write::MoveRow {
            row,
            after,
            before,
            revision,
        };
        self.write_now(project, &table, write).map(|_| ())
    }

    fn write_column(
        &mut self,
        project: PathBuf,
        table: String,
        column: String,
        kind: Option<ColType>,
        rename: Option<String>,
    ) -> Result<Vec<Column>, String> {
        let write = Write::Column {
            column,
            kind,
            rename,
        };
        self.write_now(project, &table, write)
            .map(|made| made.table.columns)
    }

    fn delete_where(
        &mut self,
        project: PathBuf,
        table: String,
        column: String,
        value: Value,
    ) -> Result<(), String> {
        self.edit_table(project, &table, |data, key| {
            data.delete_where(key, &column, &value)
        })
    }

    fn delete_column(
        &mut self,
        project: PathBuf,
        table: String,
        column: String,
    ) -> Result<Vec<Column>, String> {
        self.write_now(project, &table, Write::DeleteColumn(column))
            .map(|made| made.table.columns)
    }

    fn write_option(
        &mut self,
        project: PathBuf,
        table: String,
        column: String,
        previous: Option<String>,
        name: String,
    ) -> Result<(), String> {
        let write = Write::Option {
            column,
            previous,
            name,
        };
        self.write_now(project, &table, write).map(|_| ())
    }

    fn set_column_width(
        &mut self,
        project: PathBuf,
        table: String,
        column: String,
        width: u32,
    ) -> Result<(), String> {
        self.write_now(project, &table, Write::ColumnWidth { column, width })
            .map(|_| ())
    }

    fn set_column_format(
        &mut self,
        project: PathBuf,
        table: String,
        column: String,
        format: ColumnFormat,
    ) -> Result<(), String> {
        self.write_now(project, &table, Write::ColumnFormat { column, format })
            .map(|_| ())
    }

    fn move_column(
        &mut self,
        project: PathBuf,
        table: String,
        column: String,
        after: Option<String>,
        before: Option<String>,
    ) -> Result<(), String> {
        let write = Write::MoveColumn {
            column,
            after,
            before,
        };
        self.write_now(project, &table, write).map(|_| ())
    }

    fn write_table(&mut self, project: PathBuf, table: String, write: Write, ticket: u64) {
        let project = self.table_project(project);
        let store = self.existing_store(&project);
        self.paged.answer_on(&self.tables_thread, move || {
            match store.and_then(|store| store.write(&table, write)) {
                Ok(made) => Event::Written {
                    project,
                    table: made.table,
                    answer: Some(Answer {
                        ticket,
                        from: made.from,
                        to: made.to,
                        rows: made.rows,
                        sheet: made.sheet,
                    }),
                },
                Err(error) => Event::Refused {
                    project,
                    table,
                    ticket,
                    error,
                },
            }
        });
    }

    fn export_table(&mut self, project: PathBuf, table: String, sort: Option<Sort>, to: PathBuf) {
        let project = self.table_project(project);
        let store = self.existing_store(&project);
        self.paged.answer_on(&self.tables_thread, move || {
            let result = store.and_then(|store| {
                store
                    .lock()
                    .export_xlsx(
                        &table,
                        sort.as_ref().map(|sort| sort.column.as_str()),
                        sort.as_ref().is_some_and(|sort| sort.descending),
                        &to,
                    )
                    .map_err(|error| format!("{error:#}"))
            });
            Event::Exported {
                project,
                table,
                to,
                result,
            }
        });
    }

    fn snapshot(&mut self) -> Vec<Listing> {
        let projects: Vec<PathBuf> = self
            .projects()
            .map(|project| project.path.clone())
            .collect();
        projects
            .into_iter()
            .map(|project| Listing {
                tables: self.list_tables(project.clone()).unwrap_or_default(),
                project,
            })
            .collect()
    }
}

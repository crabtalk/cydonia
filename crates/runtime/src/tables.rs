//! The tables of the projects the runtime serves: one store per project,
//! opened on first use, and the tables thread, which reads the pages asked
//! for with `read_page`, writes exports and answers the MCP tools' reads.
//!
//! Each write puts its [`Event`] in the outbox. What the tables thread
//! answers waits for [`Runtime::poll`], and [`Runtime::waker`] is notified
//! when it arrives.

use crate::Runtime;
use artifact::table::{
    ColType, Column, ColumnFormat, Table,
    rows::{Edit, Page, Revision, Rows},
    store::{Data, Home},
};
use mcp::rail::TableCall;
use protocol::{
    table::{Event, Listing, Sort},
    tables::{self, Handler},
};
use serde_json::{Map, Value};
use std::{
    collections::HashMap,
    path::{Path, PathBuf},
    sync::{Arc, Mutex, MutexGuard, PoisonError},
};

const NO_DATABASE: &str = "this project has no table database";

/// One project's table database. A call on it waits for any other in
/// flight, on whichever thread.
#[derive(Clone)]
pub(crate) struct Store(Arc<Mutex<Data>>);

impl Store {
    fn lock(&self) -> MutexGuard<'_, Data> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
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

    fn query(&self, sql: &str) -> Result<Rows, String> {
        self.lock().query(sql).map_err(|error| error.to_string())
    }

    fn list(&self) -> Result<Vec<Table>, String> {
        self.lock().list().map_err(|error| error.to_string())
    }
}

/// The stores open, by the path of the project they belong to.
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
    /// `project` as an open project's path, where it names one.
    fn table_home(&self, project: &Path) -> PathBuf {
        match self.open_ix(project) {
            Some(ix) => self.projects[ix].project.path.clone(),
            None => project.to_path_buf(),
        }
    }

    /// The store of the project at `home`, made where `create` is set.
    /// `None` where the project has no table database and none is made.
    fn table_store(&self, home: &Path, create: bool) -> Result<Option<Store>, String> {
        let mut held = self.tables.held();
        if let Some(store) = held.get(home) {
            return Ok(Some(store.clone()));
        }
        let at = Home::Project(home.to_path_buf());
        let data = match create {
            true => Data::open(&at).map_err(|error| error.to_string())?,
            false => match Data::attach(&at) {
                Some(data) => data,
                None => return Ok(None),
            },
        };
        let store = Store(Arc::new(Mutex::new(data)));
        held.insert(home.to_path_buf(), store.clone());
        Ok(Some(store))
    }

    fn existing_store(&self, home: &Path) -> Result<Store, String> {
        self.table_store(home, false)?
            .ok_or_else(|| NO_DATABASE.to_owned())
    }

    /// A page of table `table` of the project at `project`, read on the
    /// calling thread.
    pub fn table_page(
        &self,
        project: &Path,
        table: &str,
        sort: Option<&Sort>,
        offset: i64,
        limit: i64,
    ) -> Result<Page, String> {
        self.existing_store(&self.table_home(project))?
            .page(table, sort, offset, limit)
    }

    /// Block until the tables thread has run everything asked of it so far.
    /// What it answered waits for [`Runtime::poll`].
    pub fn settle_tables(&self) {
        self.tables_thread.settle();
    }

    /// Put what the tables thread answered in the outbox.
    pub(crate) fn take_paged(&mut self) {
        while let Ok(event) = self.paged.try_recv() {
            self.outbox.tables.push(event);
        }
    }

    /// Run `edit` on table `table` by its key, mark the table written and
    /// say so.
    fn edit_table<T>(
        &mut self,
        project: &Path,
        table: &str,
        edit: impl FnOnce(&mut Data, &str) -> anyhow::Result<T>,
    ) -> Result<T, String> {
        let home = self.table_home(project);
        let store = self.existing_store(&home)?;
        let mut data = store.lock();
        let key = data.resolve(table).map_err(|error| error.to_string())?;
        let value = edit(&mut data, &key).map_err(|error| error.to_string())?;
        let touched = data.touch(&key);
        let record = data.table(&key);
        drop(data);
        if let Ok(table) = record {
            self.outbox.tables.push(Event::Written {
                project: home,
                table,
            });
        }
        touched.map_err(|error| error.to_string())?;
        Ok(value)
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
                let store = self.existing_store(&self.table_home(&project));
                Box::new(move || {
                    tables::Response::page(
                        store.and_then(|store| store.page(&table, sort.as_ref(), offset, limit)),
                    )
                })
            }
            tables::Request::query { project, sql } => {
                let store = self.existing_store(&self.table_home(&project));
                Box::new(move || tables::Response::query(store.and_then(|store| store.query(&sql))))
            }
            tables::Request::list_tables { project } => {
                let store = self.table_store(&self.table_home(&project), false);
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

    /// Run `job` on the tables thread, and hand the event it answers to the
    /// next poll.
    fn on_tables_thread(&self, job: impl FnOnce() -> Event + Send + 'static) {
        let (paged, wake) = (self.pager.clone(), self.wake.clone());
        self.tables_thread.queue(move || {
            let _ = paged.send(job());
            wake.notify_one();
        });
    }
}

impl Handler for Runtime {
    fn list_tables(&mut self, project: PathBuf) -> Result<Vec<Table>, String> {
        match self.table_store(&self.table_home(&project), false)? {
            Some(store) => store.list(),
            None => Ok(Vec::new()),
        }
    }

    fn create_table(
        &mut self,
        project: PathBuf,
        name: String,
        key: Option<String>,
        columns: Vec<Column>,
    ) -> Result<Table, String> {
        let home = self.table_home(&project);
        let store = self
            .table_store(&home, true)?
            .ok_or_else(|| NO_DATABASE.to_owned())?;
        let table = store
            .lock()
            .create(&name, key.as_deref(), &columns, None)
            .map_err(|error| error.to_string())?;
        self.outbox.tables.push(Event::Written {
            project: home,
            table: table.clone(),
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
        let project = self.table_home(&project);
        let store = self.existing_store(&project);
        self.on_tables_thread(move || {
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

    fn page(
        &mut self,
        project: PathBuf,
        table: String,
        sort: Option<Sort>,
        offset: i64,
        limit: i64,
    ) -> Result<Page, String> {
        self.table_page(&project, &table, sort.as_ref(), offset, limit)
    }

    fn query(&mut self, project: PathBuf, sql: String) -> Result<Rows, String> {
        self.existing_store(&self.table_home(&project))?.query(&sql)
    }

    fn rename_table(
        &mut self,
        project: PathBuf,
        table: String,
        name: String,
    ) -> Result<Table, String> {
        self.edit_table(&project, &table, |data, key| {
            data.update(key, Some(name.trim()), None)
        })
    }

    fn archive_table(
        &mut self,
        project: PathBuf,
        table: String,
        archived: bool,
    ) -> Result<(), String> {
        self.edit_table(&project, &table, |data, key| data.archive(key, archived))
    }

    fn remove_table(&mut self, project: PathBuf, table: String) -> Result<String, String> {
        let home = self.table_home(&project);
        let store = self.existing_store(&home)?;
        let mut data = store.lock();
        let key = data.resolve(&table).map_err(|error| error.to_string())?;
        data.remove(&key).map_err(|error| error.to_string())?;
        drop(data);
        self.outbox.tables.push(Event::Removed {
            project: home,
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
        self.edit_table(&project, &table, |data, key| {
            data.write_cells_at(key, &edits, revision)
        })
    }

    fn insert_rows(
        &mut self,
        project: PathBuf,
        table: String,
        rows: Vec<Map<String, Value>>,
    ) -> Result<Vec<i64>, String> {
        self.edit_table(&project, &table, |data, key| data.insert(key, &rows))
    }

    fn add_rows(
        &mut self,
        project: PathBuf,
        table: String,
        count: i64,
    ) -> Result<Vec<i64>, String> {
        self.edit_table(&project, &table, |data, key| data.add_rows(key, count))
    }

    fn delete_rows(
        &mut self,
        project: PathBuf,
        table: String,
        rowids: Vec<i64>,
    ) -> Result<(), String> {
        self.edit_table(&project, &table, |data, key| data.delete_rows(key, &rowids))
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
        self.edit_table(&project, &table, |data, key| {
            data.move_row(key, row, after, before, revision)
        })
    }

    fn write_column(
        &mut self,
        project: PathBuf,
        table: String,
        column: String,
        kind: Option<ColType>,
        rename: Option<String>,
    ) -> Result<Vec<Column>, String> {
        self.edit_table(&project, &table, |data, key| {
            data.write_column(key, &column, kind, rename.as_deref())
        })
    }

    fn delete_column(
        &mut self,
        project: PathBuf,
        table: String,
        column: String,
    ) -> Result<Vec<Column>, String> {
        self.edit_table(&project, &table, |data, key| data.drop_column(key, &column))
    }

    fn write_option(
        &mut self,
        project: PathBuf,
        table: String,
        column: String,
        previous: Option<String>,
        name: String,
    ) -> Result<(), String> {
        self.edit_table(&project, &table, |data, key| {
            data.write_option(key, &column, previous.as_deref(), &name)
        })
    }

    fn set_column_width(
        &mut self,
        project: PathBuf,
        table: String,
        column: String,
        width: u32,
    ) -> Result<(), String> {
        self.edit_table(&project, &table, |data, key| {
            data.set_column_width(key, &column, width)
        })
    }

    fn set_column_format(
        &mut self,
        project: PathBuf,
        table: String,
        column: String,
        format: ColumnFormat,
    ) -> Result<(), String> {
        self.edit_table(&project, &table, |data, key| {
            data.set_column_format(key, &column, format)
        })
    }

    fn move_column(
        &mut self,
        project: PathBuf,
        table: String,
        column: String,
        after: Option<String>,
        before: Option<String>,
    ) -> Result<(), String> {
        self.edit_table(&project, &table, |data, key| {
            data.move_column(key, &column, after.as_deref(), before.as_deref())
        })
    }

    fn export_table(&mut self, project: PathBuf, table: String, sort: Option<Sort>, to: PathBuf) {
        let project = self.table_home(&project);
        let store = self.existing_store(&project);
        self.on_tables_thread(move || {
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

use crate::model::{
    host::Host,
    table::Table,
    workspace::{Entry, ExportFailed, Workspace},
};
use artifact::{
    kind::Kind,
    table::{ColType, Column, Home},
};
use bezel::gpui::{App, Context, Entity};
use futures::channel::oneshot;
use protocol::{
    table::{Answer, Event, Sort, Write},
    tables::Handler as _,
};
use std::path::{Path, PathBuf};

const UNTITLED: &str = "Untitled";

impl Workspace {
    pub fn new_table(&mut self, cx: &mut Context<Self>) -> Option<usize> {
        let ix = self.create_table(cx)?;
        self.open_table(self.active?, ix, cx);
        Some(ix)
    }

    pub fn create_table(&mut self, cx: &mut Context<Self>) -> Option<usize> {
        if !self.settings.features.tables {
            return None;
        }
        let project = self.projects.get(self.active?)?;
        let mut name = UNTITLED.to_owned();
        for n in 2.. {
            if !project
                .tables
                .iter()
                .any(|held| held.table.read(cx).record.name == name)
            {
                break;
            }
            name = format!("{UNTITLED} {n}");
        }
        let path = project.path.clone();
        let key = self
            .run_projects(cx, |runtime| {
                runtime.create_table(
                    Home::Project(path),
                    name,
                    None,
                    vec![Column {
                        name: "Name".into(),
                        kind: ColType::Text,
                    }],
                )
            })
            .ok()?
            .key;
        self.projects.get(self.active?)?.table_ix(&key)
    }

    pub fn open_table(&mut self, project: usize, ix: usize, cx: &mut Context<Self>) {
        let Some(open) = self.projects.get_mut(project) else {
            return;
        };
        let Some(held) = open.tables.get(ix) else {
            return;
        };
        let id = held.key.clone();
        open.table = Some(ix);
        open.load_table(ix, cx);
        self.active = Some(project);
        self.remember(project, Kind::Table, id, cx);
        cx.notify();
    }

    pub fn delete_table(&mut self, project: usize, ix: usize, cx: &mut Context<Self>) {
        let Some(open) = self.projects.get(project) else {
            return;
        };
        let Some(held) = open.tables.get(ix).cloned() else {
            return;
        };
        let (path, key) = (open.path.clone(), held.key.clone());
        if let Err(error) =
            self.run_projects(cx, |runtime| runtime.remove_table(Home::Project(path), key))
        {
            held.table.update(cx, |table, cx| {
                table.error = Some(error);
                cx.notify();
            });
        }
    }

    pub fn table_entity(&self, entry: &Entry) -> Option<&Entity<Table>> {
        if !self.settings.features.tables || entry.kind != Kind::Table {
            return None;
        }
        let project = self.project(entry.project)?;
        Some(&project.tables.get(project.table_ix(&entry.id)?)?.table)
    }

    /// Queue `write` on table `entry`, asked of the runtime once the writes
    /// queued before it are answered and made on its tables thread. Its
    /// answer is applied as the runtime's other writes are, and the future
    /// resolves to it; its error is also the sheet's it was written to.
    pub fn write_table(
        &mut self,
        entry: &Entry,
        write: Write,
        cx: &mut Context<Self>,
    ) -> impl Future<Output = Result<Answer, String>> + use<> {
        let source = self.table_entity(entry).cloned();
        self.write_sheet(entry, source, write, cx)
    }

    /// The entity of the sheet `sheet` of table `entry`, or of its first.
    pub fn sheet_entity(
        &self,
        entry: &Entry,
        sheet: Option<u32>,
        cx: &App,
    ) -> Option<Entity<Table>> {
        if !self.settings.features.tables || entry.kind != Kind::Table {
            return None;
        }
        let project = self.project(entry.project)?;
        project
            .tables
            .get(project.table_ix(&entry.id)?)?
            .sheet(sheet, cx)
    }

    /// [`Self::write_table`] on the sheet `source` of table `entry`.
    pub fn write_sheet(
        &mut self,
        entry: &Entry,
        source: Option<Entity<Table>>,
        write: Write,
        cx: &mut Context<Self>,
    ) -> impl Future<Output = Result<Answer, String>> + use<> {
        let (reply, answer) = oneshot::channel();
        match source {
            Some(source) => {
                let ask = source.update(cx, |table, cx| {
                    cx.notify();
                    table.queue(write, reply)
                });
                if ask {
                    self.ask_write(entry.clone(), source, cx);
                }
            }
            None => {
                let _ = reply.send(Err("table is no longer open".to_owned()));
            }
        }
        async move {
            answer
                .await
                .unwrap_or_else(|_| Err("the write was not answered".to_owned()))
        }
    }

    /// Ask the runtime for the next write queued on `source`, the table
    /// `entry` names.
    fn ask_write(&mut self, entry: Entry, source: Entity<Table>, cx: &mut Context<Self>) {
        let Some((write, reply)) = source.update(cx, |table, _| table.next_write()) else {
            return;
        };
        let table = source.read(cx);
        let (home, key) = (
            Home::Project(table.project.clone()),
            table.record.key.clone(),
        );
        let answer = Host::ask(cx, move |runtime, ticket| {
            runtime.write_table(home, key, write, ticket)
        });
        cx.spawn(async move |this, cx| {
            let event = answer.await;
            let _ = this.update(cx, |workspace, cx| {
                let (result, written) = match event {
                    Ok(Event::Written {
                        home,
                        table,
                        answer: Some(answer),
                    }) => (
                        Ok(answer),
                        Some(Event::Written {
                            home,
                            table,
                            answer: None,
                        }),
                    ),
                    Ok(Event::Refused { error, .. }) => (Err(error), None),
                    _ => (Err("the write was not answered".to_owned()), None),
                };
                // Taken before the tables are read again, so the cells the
                // write held go once that read lands.
                source.update(cx, |table, cx| {
                    table.wrote(result.as_ref().ok());
                    table.error = result.as_ref().err().cloned();
                    cx.notify();
                });
                if let Some(written) = written {
                    workspace.apply_table(written, cx);
                }
                workspace.wrote(&entry, &result, cx);
                let _ = reply.send(result);
                workspace.ask_write(entry, source, cx);
            });
        })
        .detach();
    }

    /// Take what a write to table `entry` came to.
    fn wrote(&mut self, entry: &Entry, result: &Result<Answer, String>, cx: &mut Context<Self>) {
        if result.is_ok() && self.preview.as_ref().and_then(|member| member.entry()) == Some(entry)
        {
            self.preview = None;
        }
        cx.notify();
    }

    pub fn rename_table(
        &mut self,
        entry: &Entry,
        name: String,
        cx: &mut Context<Self>,
    ) -> impl Future<Output = Result<(), String>> + use<> {
        let written = self.write_table(entry, Write::Rename(name), cx);
        async move { written.await.map(|_| ()) }
    }

    pub fn archive_table(
        &mut self,
        entry: &Entry,
        archived: bool,
        cx: &mut Context<Self>,
    ) -> impl Future<Output = Result<(), String>> + use<> {
        let written = self.write_table(entry, Write::Archive(archived), cx);
        async move { written.await.map(|_| ()) }
    }

    /// Write table `entry` as an `.xlsx` at `to`, ordered as it is on
    /// screen. A failure is emitted as [`ExportFailed`].
    pub fn export_table(&mut self, entry: &Entry, to: PathBuf, cx: &mut Context<Self>) {
        let Some(source) = self.table_entity(entry) else {
            return;
        };
        let table = source.read(cx);
        let (home, key, sort): (Home, String, Option<Sort>) = (
            Home::Project(table.project.clone()),
            table.record.key.clone(),
            table.sort.clone(),
        );
        self.run_projects(cx, |runtime| runtime.export_table(home, key, sort, to));
    }

    /// Apply what a `tables` call made, or what it asked for arriving.
    pub(super) fn apply_table(&mut self, event: Event, cx: &mut Context<Self>) {
        match event {
            Event::Written { home, .. } | Event::Removed { home, .. } => {
                if let Home::Project(project) = home
                    && let Some(open) = self.open_at(&project)
                {
                    self.projects[open].reload_tables(cx);
                    cx.notify();
                }
            }
            Event::Paged { .. } | Event::Continued { .. } | Event::Refused { .. } => {}
            Event::Exported { result, .. } => {
                if let Err(error) = result {
                    cx.emit(ExportFailed { error });
                }
            }
        }
    }

    /// Where the project at `path` is listed.
    fn open_at(&mut self, path: &Path) -> Option<usize> {
        let id = self.ids.intern(path);
        self.project_ix(id)
    }
}

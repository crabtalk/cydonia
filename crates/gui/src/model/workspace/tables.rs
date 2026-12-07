use crate::model::{
    host::Host,
    table::Table,
    workspace::{Entry, ExportFailed, Workspace},
};
use artifact::{
    kind::Kind,
    table::{ColType, Column, Home},
};
use bezel::gpui::{Context, Entity};
use futures::channel::oneshot;
use protocol::{
    table::{Answer, Event, Sort, Write},
    tables::Handler as _,
};
use runtime::Runtime;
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

    /// Run `edit` on the runtime now, with the table's home and key, once the
    /// write asked of the tables thread is made. Its error is the table's;
    /// the pages held are asked again once it is written.
    fn edit_table<T>(
        &mut self,
        entry: &Entry,
        cx: &mut Context<Self>,
        edit: impl FnOnce(&mut Runtime, Home, String) -> Result<T, String>,
    ) -> Result<T, String> {
        let table = self
            .table_entity(entry)
            .ok_or("table is no longer open")?
            .read(cx);
        let (project, key, writing) = (
            Home::Project(table.project.clone()),
            table.record.key.clone(),
            table.writing,
        );
        let result = self.run_projects(cx, |runtime| {
            if writing {
                runtime.settle_tables();
            }
            edit(runtime, project, key)
        });
        self.wrote(entry, &result, cx);
        result
    }

    /// Queue `write` on table `entry`, asked of the runtime once the writes
    /// queued before it are answered and made on its tables thread. Its
    /// answer is applied as the runtime's other writes are, and the future
    /// resolves to it; its error is also the table's.
    pub fn write_table(
        &mut self,
        entry: &Entry,
        write: Write,
        cx: &mut Context<Self>,
    ) -> impl Future<Output = Result<Answer, String>> + use<> {
        let (reply, answer) = oneshot::channel();
        match self.table_entity(entry).cloned() {
            Some(source) => {
                if source.update(cx, |table, _| table.queue(write, reply)) {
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
                let result = match event {
                    Ok(Event::Written {
                        home,
                        table,
                        answer: Some(answer),
                    }) => {
                        workspace.apply_table(
                            Event::Written {
                                home,
                                table,
                                answer: None,
                            },
                            cx,
                        );
                        Ok(answer)
                    }
                    Ok(Event::Refused { error, .. }) => Err(error),
                    _ => Err("the write was not answered".to_owned()),
                };
                source.update(cx, |table, cx| {
                    table.wrote(result.as_ref().ok());
                    cx.notify();
                });
                workspace.wrote(&entry, &result, cx);
                let _ = reply.send(result);
                workspace.ask_write(entry, source, cx);
            });
        })
        .detach();
    }

    /// Take what a write to table `entry` came to: its error is the table's.
    fn wrote<T>(&mut self, entry: &Entry, result: &Result<T, String>, cx: &mut Context<Self>) {
        if result.is_ok() && self.preview.as_ref().and_then(|member| member.entry()) == Some(entry)
        {
            self.preview = None;
        }
        if let Some(source) = self.table_entity(entry) {
            source.update(cx, |table, cx| {
                table.error = result.as_ref().err().cloned();
                cx.notify();
            });
        }
        cx.notify();
    }

    pub fn rename_table(
        &mut self,
        entry: &Entry,
        name: String,
        cx: &mut Context<Self>,
    ) -> Result<(), String> {
        self.edit_table(entry, cx, |runtime, project, key| {
            runtime.rename_table(project, key, name).map(|_| ())
        })
    }

    pub fn archive_table(
        &mut self,
        entry: &Entry,
        archived: bool,
        cx: &mut Context<Self>,
    ) -> Result<(), String> {
        self.edit_table(entry, cx, |runtime, project, key| {
            runtime.archive_table(project, key, archived)
        })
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
            Event::Paged { .. } | Event::Refused { .. } => {}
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

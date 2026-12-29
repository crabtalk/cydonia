use crate::model::{
    host::{Answered as _, Host},
    project::{Machine, ProjectId},
    table::Table,
    workspace::{Entry, ExportFailed, Workspace},
};
use artifact::{
    kind::Kind,
    table::{ColType, Column, Table as Record},
};
use bezel::gpui::{App, Context, Entity, Task};
use futures::channel::oneshot;
use protocol::{
    table::{Answer, Event, Sort, Write},
    tables,
};
use std::path::{Path, PathBuf};

const UNTITLED: &str = "Untitled";

impl Workspace {
    pub fn new_table(&mut self, cx: &mut Context<Self>) -> Task<Option<usize>> {
        self.create_table(cx).answered(self, cx, |this, ix, cx| {
            let ix = ix?;
            this.open_table(this.active?, ix, cx);
            Some(ix)
        })
    }

    pub fn create_table(&mut self, cx: &mut Context<Self>) -> Task<Option<usize>> {
        let Some(project) = self
            .active
            .filter(|_| self.settings.features.tables)
            .and_then(|ix| self.projects.get(ix))
        else {
            return Task::ready(None);
        };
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
        let (id, machine, create) = (
            project.id,
            project.machine,
            tables::Request::create_table {
                project: project.path.clone(),
                name,
                key: None,
                columns: vec![Column {
                    name: "Name".into(),
                    kind: ColType::Text,
                }],
            },
        );
        self.call(machine, create, cx)
            .answered(self, cx, move |this, made, cx| {
                let tables::Response::create_table(Ok(table)) = made else {
                    return None;
                };
                let ix = this.project_ix(id)?;
                Some(this.projects[ix].hold_table(table, cx))
            })
    }

    /// List the tables of the project `project` as it opens, before this
    /// returns where it is on this machine.
    pub fn list_tables(&mut self, project: ProjectId, cx: &mut Context<Self>) {
        let Some(open) = self.project(project) else {
            return;
        };
        let list = tables::Request::list_tables {
            project: open.path.clone(),
        };
        Host::call(cx, open.machine, list)
            .answered(self, cx, move |this, listed, cx| {
                if let tables::Response::list_tables(listed) = listed {
                    this.take_tables(project, listed, cx);
                }
            })
            .detach();
    }

    /// List the tables of the open project `project` again. Answers whether
    /// the list moved.
    pub fn reload_tables(&mut self, project: ProjectId, cx: &mut Context<Self>) -> Task<bool> {
        let Some(open) = self.project(project) else {
            return Task::ready(false);
        };
        let path = open.path.clone();
        let listed: oneshot::Receiver<Event> = Host::ask(cx, open.machine, move |ticket| {
            tables::Request::fetch_tables {
                project: path,
                ticket,
            }
        });
        cx.spawn(async move |this, cx| {
            let Ok(Event::Listed { tables, .. }) = listed.await else {
                return false;
            };
            this.update(cx, |this, cx| this.take_tables(project, tables, cx))
                .unwrap_or(false)
        })
    }

    /// Hold `listed` as the tables of `project`, where it is still open.
    /// Answers whether the list moved.
    fn take_tables(
        &mut self,
        project: ProjectId,
        listed: Result<Vec<Record>, String>,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(ix) = self.project_ix(project) else {
            return false;
        };
        let moved = self.projects[ix].take_tables(listed, cx);
        if moved {
            cx.notify();
        }
        moved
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
        let remove = tables::Request::remove_table {
            project: open.path.clone(),
            table: held.key.clone(),
        };
        self.call(open.machine, remove, cx)
            .answered(self, cx, move |_, removed, cx| {
                if let tables::Response::remove_table(Err(error)) = removed {
                    held.table.update(cx, |table, cx| {
                        table.error = Some(error);
                        cx.notify();
                    });
                }
            })
            .detach();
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
        let (machine, project, key) = (
            table.machine,
            table.project.clone(),
            table.record.key.clone(),
        );
        let answer = Host::ask(cx, machine, move |ticket| tables::Request::write_table {
            project,
            table: key,
            write,
            ticket,
        });
        cx.spawn(async move |this, cx| {
            let event = answer.await;
            let _ = this.update(cx, |workspace, cx| {
                let (result, written) = match event {
                    Ok(Event::Written {
                        project,
                        table,
                        answer: Some(answer),
                    }) => (
                        Ok(answer),
                        Some(Event::Written {
                            project,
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
                    let left = match &written {
                        Some(Event::Written { table, .. }) => Some(table),
                        _ => None,
                    };
                    table.wrote(result.as_ref().ok().zip(left));
                    table.error = result.as_ref().err().cloned();
                    cx.notify();
                });
                if let Some(written) = written {
                    workspace.apply_table(machine, written, cx);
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
        if table.machine != Machine::Local {
            cx.emit(ExportFailed {
                error: "the table is on another machine".to_owned(),
            });
            return;
        }
        let (project, key, sort): (PathBuf, String, Option<Sort>) = (
            table.project.clone(),
            table.record.key.clone(),
            table.sort.clone(),
        );
        let export = tables::Request::export_table {
            project,
            table: key,
            sort,
            to,
        };
        self.call(Machine::Local, export, cx).detach();
    }

    /// Apply what a `tables` call made, or what it asked for arriving.
    pub(super) fn apply_table(&mut self, machine: Machine, event: Event, cx: &mut Context<Self>) {
        match event {
            Event::Written { project, .. } | Event::Removed { project, .. } => {
                if let Some(open) = self.open_at(machine, &project) {
                    let project = self.projects[open].id;
                    self.reload_tables(project, cx).detach();
                    cx.notify();
                }
            }
            Event::Listed { .. }
            | Event::Paged { .. }
            | Event::Continued { .. }
            | Event::Refused { .. } => {}
            Event::Exported { result, .. } => {
                if let Err(error) = result {
                    cx.emit(ExportFailed { error });
                }
            }
        }
    }

    /// Where the project at `path` on `machine` is listed.
    fn open_at(&mut self, machine: Machine, path: &Path) -> Option<usize> {
        let id = self.ids.intern(machine, path);
        self.project_ix(id)
    }
}

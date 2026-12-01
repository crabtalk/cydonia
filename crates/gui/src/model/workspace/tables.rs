use crate::{
    data::{ColType, Column},
    model::{
        table::Table,
        workspace::{Entry, ExportFailed, Workspace},
    },
};
use artifact::kind::Kind;
use bezel::gpui::{Context, Entity};
use protocol::{
    table::{Event, Sort},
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
                    path,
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
        if let Err(error) = self.run_projects(cx, |runtime| runtime.remove_table(path, key)) {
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

    /// Run `edit` on the runtime with the table's project path and key, then
    /// read the pages of it held again. Its error is the table's.
    pub fn edit_table<T>(
        &mut self,
        entry: &Entry,
        cx: &mut Context<Self>,
        edit: impl FnOnce(&mut Runtime, PathBuf, String) -> Result<T, String>,
    ) -> Result<T, String> {
        let source = self
            .table_entity(entry)
            .cloned()
            .ok_or("table is no longer open")?;
        let (project, key) = {
            let table = source.read(cx);
            (table.project.clone(), table.record.key.clone())
        };
        let result = self.run_projects(cx, |runtime| edit(runtime, project, key));
        if result.is_ok() && self.preview.as_ref().and_then(|member| member.entry()) == Some(entry)
        {
            self.preview = None;
        }
        let source = self.table_entity(entry).cloned().unwrap_or(source);
        source.update(cx, |table, cx| {
            match &result {
                Ok(_) => {
                    table.error = None;
                    table.refresh(cx);
                }
                Err(error) => table.error = Some(error.clone()),
            }
            cx.notify();
        });
        cx.notify();
        result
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
        let (project, key, sort): (PathBuf, String, Option<Sort>) = (
            table.project.clone(),
            table.record.key.clone(),
            table.sort.clone(),
        );
        self.run_projects(cx, |runtime| runtime.export_table(project, key, sort, to));
    }

    /// Apply what a `tables` call made, or what it asked for arriving.
    pub(super) fn apply_table(&mut self, event: Event, cx: &mut Context<Self>) {
        match event {
            Event::Written { project, .. } | Event::Removed { project, .. } => {
                if let Some(open) = self.open_at(&project) {
                    self.projects[open].reload_tables(cx);
                    cx.notify();
                }
            }
            Event::Paged {
                project,
                table,
                ticket,
                offset,
                page,
            } => {
                let Some(open) = self.open_at(&project) else {
                    return;
                };
                let open = &self.projects[open];
                if let Some(ix) = open.table_ix(&table) {
                    open.tables[ix]
                        .table
                        .clone()
                        .update(cx, |held, cx| held.paged(ticket, offset, page, cx));
                }
            }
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

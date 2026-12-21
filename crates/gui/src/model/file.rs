use crate::model::{
    disk::{self, Files},
    host::Host,
    mirror::Mirror,
    project::Machine,
    watch::{directory::Directory, path::Changes},
    workspace::Workspace,
};
use bezel::gpui::{
    AnyEntity, App, AppContext as _, Context, Entity, Global, Subscription, Task, WeakEntity,
};
use std::{collections::HashMap, path::PathBuf};

#[derive(Default)]
struct OpenFiles(HashMap<(Machine, PathBuf), WeakEntity<File>>);
impl Global for OpenFiles {}

/// A text file on a machine, read again when it changes there.
pub struct File {
    pub machine: Machine,
    pub path: PathBuf,
    pub result: Option<Result<String, String>>,
    revision: u64,
    /// What says the file changed: its own watch on this machine, its
    /// directory's on another.
    _changes: AnyEntity,
    _watch: Subscription,
    _load: Option<Task<()>>,
}

impl File {
    pub fn open(
        machine: Machine,
        path: PathBuf,
        workspace: WeakEntity<Workspace>,
        cx: &mut App,
    ) -> Entity<Self> {
        let path = match machine {
            Machine::Local => <dyn Files>::global(cx).resolve(&path),
            Machine::Saved(_) => path,
        };
        let key = (machine, path.clone());
        let files = &mut cx.default_global::<OpenFiles>().0;
        files.retain(|_, file| file.is_upgradable());
        if let Some(file) = files.get(&key).and_then(WeakEntity::upgrade) {
            return file;
        }
        let file = cx.new(|cx: &mut Context<Self>| {
            let (changes, watch) = match machine {
                Machine::Local => {
                    let changes = Changes::open(path.clone(), workspace, cx);
                    let watch = cx.observe(&changes, |this, _, cx| this.load(cx));
                    (changes.into_any(), watch)
                }
                Machine::Saved(_) => {
                    let dir = path.parent().unwrap_or(&path).to_path_buf();
                    let directory = Directory::open(machine, dir, workspace, cx);
                    let watch = cx.observe(&directory, |this, _, cx| this.load(cx));
                    (directory.into_any(), watch)
                }
            };
            let mut file = Self {
                machine,
                path,
                result: None,
                revision: 0,
                _changes: changes,
                _watch: watch,
                _load: None,
            };
            file.load(cx);
            file
        });
        cx.default_global::<OpenFiles>()
            .0
            .insert(key, file.downgrade());
        file
    }

    /// The file `local` names as this desktop reads it: on this machine, or,
    /// where it is the mirror's link of a file on another, there.
    pub fn open_local(
        local: PathBuf,
        workspace: WeakEntity<Workspace>,
        cx: &mut App,
    ) -> Entity<Self> {
        match Mirror::remote(cx, &local) {
            Some((id, path)) => Self::open(Machine::Saved(id), path, workspace, cx),
            None => Self::open(Machine::Local, local, workspace, cx),
        }
    }

    fn load(&mut self, cx: &mut Context<Self>) {
        let revision = self.revision;
        let read = Self::read(self.machine, self.path.clone(), cx);
        self._load = Some(cx.spawn(async move |this, cx| {
            let result = read.await;
            let _ = this.update(cx, |this, cx| this.receive(revision, result, cx));
        }));
    }

    /// The text of the file at `path` on `machine`, read off the window's
    /// thread.
    pub fn read(machine: Machine, path: PathBuf, cx: &App) -> Task<Result<String, String>> {
        let files = <dyn Files>::global(cx);
        cx.spawn(async move |cx| {
            let result = match machine {
                Machine::Local => {
                    cx.background_executor()
                        .spawn(async move { files.read_text(&path) })
                        .await
                }
                Machine::Saved(_) => Host::read(cx, machine, path, disk::TEXT_LIMIT)
                    .await
                    .map_err(anyhow::Error::msg)
                    .and_then(disk::text),
            };
            result.map_err(|error| format!("{error:#}"))
        })
    }

    pub fn publish(&mut self, result: Result<String, String>, cx: &mut Context<Self>) {
        self.revision += 1;
        if self.result.as_ref() != Some(&result) {
            self.result = Some(result);
            cx.notify();
        }
    }

    fn receive(&mut self, revision: u64, result: Result<String, String>, cx: &mut Context<Self>) {
        if revision == self.revision {
            self.publish(result, cx);
        }
    }
}

#[cfg(test)]
#[path = "../../tests/unit/file_source.rs"]
mod tests;

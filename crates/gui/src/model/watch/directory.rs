//! A directory a machine's runtime watches, outside its `.cydonia/`: one
//! entity per machine and root however many hold it, notifying once what changes under it goes
//! quiet. The runtime's watch is taken down when the last holder lets go.

use crate::model::{host::Host, project::Machine, workspace::Workspace};
use bezel::gpui::{App, AppContext as _, Context, Entity, Task, WeakEntity};
use protocol::files;
use runtime::watch;
use std::path::PathBuf;

pub struct Directory {
    pub machine: Machine,
    pub root: PathBuf,
    /// Whose settings the quiet is read from.
    workspace: WeakEntity<Workspace>,
    /// The wait for the quiet, while one is under way.
    settle: Option<Task<()>>,
}

impl Directory {
    /// The watch on `root` on `machine`: the one already held, or a new one.
    pub fn open(
        machine: Machine,
        root: PathBuf,
        workspace: WeakEntity<Workspace>,
        cx: &mut App,
    ) -> Entity<Self> {
        let key = (machine, root.clone());
        let held = cx
            .global::<Host>()
            .directories
            .get(&key)
            .and_then(WeakEntity::upgrade);
        if let Some(directory) = held {
            return directory;
        }
        Host::call(cx, machine, files::Request::watch { root: root.clone() }).detach();
        let directory = cx.new(|cx: &mut Context<Self>| {
            let watched = key.clone();
            cx.on_release(move |_, cx| {
                let directories = &mut cx.global_mut::<Host>().directories;
                if directories
                    .get(&watched)
                    .is_some_and(|held| held.upgrade().is_none())
                {
                    directories.remove(&watched);
                }
                let (machine, root) = watched;
                Host::call(cx, machine, files::Request::unwatch { root }).detach();
            })
            .detach();
            Self {
                machine,
                root: root.clone(),
                workspace,
                settle: None,
            }
        });
        cx.global_mut::<Host>()
            .directories
            .insert(key, directory.downgrade());
        directory
    }

    /// Something under the root changed: notify once the watch bounce passes
    /// with nothing more.
    pub(crate) fn changed(&mut self, cx: &mut Context<Self>) {
        let workspace = self.workspace.clone();
        self.settle = Some(cx.spawn(async move |this, cx| {
            let delay = workspace
                .read_with(cx, |workspace, _| {
                    watch::bounce(workspace.settings.watch_bounce)
                })
                .unwrap_or_else(|_| watch::bounce(watch::BOUNCE));
            cx.background_executor().timer(delay).await;
            let _ = this.update(cx, |this, cx| {
                this.settle = None;
                cx.notify();
            });
        }));
    }
}

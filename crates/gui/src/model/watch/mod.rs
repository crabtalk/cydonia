//! The window's watches: the apps' records and loaded folders, a file a view
//! opens ([`path`]) and a directory the right panel shows ([`directory`]).

use crate::model::workspace::Workspace;
use bezel::gpui::{Context, Task};
use futures::{StreamExt as _, channel::mpsc};
use runtime::watch;

/// A live watch. Dropping it is what takes the watch down.
pub struct Watch {
    /// Held rather than detached: the watcher lives inside the task, and
    /// dropping the task is what drops it.
    _pump: Task<()>,
}

impl Watch {
    /// Watch the apps' records and loaded folders, and tell the workspace
    /// which apps moved once they go quiet. Armed again when a record moves,
    /// so a folder loaded since is watched.
    pub fn apps(cx: &mut Context<Workspace>) -> Self {
        let pump = cx.spawn(async move |workspace, cx| {
            loop {
                let (tx, mut changes) = mpsc::unbounded::<String>();
                let changed = move |id: &str| {
                    let _ = tx.unbounded_send(id.to_owned());
                };
                let Some(_watching) = artifact::app::watch(changed) else {
                    return;
                };
                loop {
                    let Some(first) = changes.next().await else {
                        return;
                    };
                    let settle = workspace
                        .read_with(cx, |workspace, _| {
                            watch::bounce(workspace.settings.watch_bounce)
                        })
                        .unwrap_or_else(|_| watch::bounce(watch::BOUNCE));
                    cx.background_executor().timer(settle).await;
                    let mut ids = vec![first];
                    while let Ok(id) = changes.try_recv() {
                        if !ids.contains(&id) {
                            ids.push(id);
                        }
                    }
                    let held = workspace
                        .update(cx, |workspace, cx| workspace.apps_changed(&ids, cx))
                        .is_ok();
                    if !held {
                        return;
                    }
                    if ids.iter().any(String::is_empty) {
                        break;
                    }
                }
            }
        });
        Self { _pump: pump }
    }
}

pub mod directory;
pub mod path;

//! Everything under a directory, watched for an entity that draws from it.

use crate::model::{disk::Files, watch};
use bezel::gpui::{Context, Task};
use futures::{StreamExt as _, channel::mpsc};
use std::{
    path::{Path, PathBuf},
    time::Duration,
};

/// How often a tree no watch could be put on is read again.
const POLL: Duration = Duration::from_secs(3);

/// Call `moved` on the entity with the paths under `root` that changed,
/// relative to it, once a run of changes goes quiet. `keep` sees each relative
/// path on the watcher's thread and drops what the entity does not draw from.
/// An empty list means the platform could not say which paths moved. Where no
/// watch can be put on `root`, `moved` is called with an empty list every
/// [`POLL`].
pub fn pump<T: 'static>(
    root: PathBuf,
    keep: impl Fn(&Path) -> bool + Send + 'static,
    moved: impl Fn(&mut T, Vec<PathBuf>, &mut Context<T>) + 'static,
    cx: &mut Context<T>,
) -> Task<()> {
    let files = <dyn Files>::global(cx);
    cx.spawn(async move |this, cx| {
        let (tx, mut knocks) = mpsc::unbounded::<Vec<PathBuf>>();
        let watching = cx
            .background_executor()
            .spawn(async move {
                let resolved = files.resolve(&root);
                files.watch_tree(
                    &root,
                    Box::new(move |paths: Vec<PathBuf>| {
                        if paths.is_empty() {
                            let _ = tx.unbounded_send(paths);
                            return;
                        }
                        let kept: Vec<PathBuf> = paths
                            .iter()
                            .filter_map(|path| path.strip_prefix(&resolved).ok())
                            .filter(|path| keep(path))
                            .map(Path::to_path_buf)
                            .collect();
                        if !kept.is_empty() {
                            let _ = tx.unbounded_send(kept);
                        }
                    }),
                )
            })
            .await;
        let Some(_watching) = watching else {
            loop {
                cx.background_executor().timer(POLL).await;
                if this
                    .update(cx, |this, cx| moved(this, Vec::new(), cx))
                    .is_err()
                {
                    return;
                }
            }
        };
        while let Some(mut paths) = knocks.next().await {
            cx.background_executor()
                .timer(watch::bounce(watch::BOUNCE))
                .await;
            let mut unknown = paths.is_empty();
            while let Ok(more) = knocks.try_recv() {
                unknown |= more.is_empty();
                paths.extend(more);
            }
            if unknown {
                paths.clear();
            }
            paths.sort();
            paths.dedup();
            if this.update(cx, |this, cx| moved(this, paths, cx)).is_err() {
                return;
            }
        }
    })
}

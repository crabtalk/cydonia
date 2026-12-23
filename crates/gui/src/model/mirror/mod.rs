//! A connected machine's files as this desktop reads them: each at the path
//! it has on its machine under `<data>/remote/<machine>/files/`, a hard link
//! to the blob of its content hash. A view tracks the paths it shows
//! ([`Mirror::track`]); the machine reports the files under each with their
//! hashes, a blob not held is fetched through its `files` service, and every
//! tracked file whose blob is held is linked in place. A link is removed when
//! nothing tracks its path. The hashes reported stay while the window runs,
//! so a path tracked again while its machine is not connected shows what is
//! held.

use crate::model::{host::Host, mirror::blobs::Blobs, project::Machine};
use anyhow::bail;
use bezel::gpui::{self, App, AppContext as _, AsyncApp, Entity, Global, WeakEntity};
use cupola::client::host::HostId;
use futures::channel::oneshot;
use protocol::{
    file::{self, Hashed},
    files,
};
use std::{
    collections::{HashMap, HashSet, VecDeque},
    io::Write as _,
    path::{Component, Path, PathBuf},
};

/// Where the mirror is, under the data directory.
const DIR: &str = "remote";
/// How many bytes the blobs are held to, every machine's together.
const CAP: u64 = 2 << 30;
/// How many blobs are fetched at once from each machine.
const FETCHES: usize = 2;

pub mod blobs;

/// The files of every machine the window has tracked.
pub struct Mirror {
    pub blobs: Blobs,
    machines: HashMap<HostId, Held>,
}

/// What the window holds of one machine's files.
#[derive(Default)]
struct Held {
    /// The files under each path, as the machine last reported them.
    reported: HashMap<PathBuf, Vec<Hashed>>,
    /// Each path tracked now.
    tracked: HashMap<PathBuf, WeakEntity<Tracked>>,
    /// The hash each linked file, by its path here, is a link to.
    linked: HashMap<PathBuf, String>,
    /// The files whose blobs are to be fetched, first first.
    queue: VecDeque<Hashed>,
    /// The hashes being fetched.
    fetching: HashSet<String>,
}

/// A path on a machine the window shows, tracked while this is held.
/// Notifies when a link under it is made or removed, or it turns ready.
pub struct Tracked {
    pub machine: HostId,
    pub path: PathBuf,
    /// Whether the machine reported its files and each is linked.
    pub ready: bool,
    /// How many times links under it were made or removed.
    pub landed: u64,
    waiting: Vec<oneshot::Sender<()>>,
}

impl Global for Mirror {}

impl Mirror {
    /// Install the mirror, under the data directory. Nothing is read or
    /// written before a machine's file is.
    pub fn install(cx: &mut App) {
        let dir = runtime::config::data_dir()
            .unwrap_or_else(|_| std::env::temp_dir().join("cydonia"))
            .join(DIR);
        cx.set_global(Self {
            blobs: Blobs::new(dir, CAP),
            machines: HashMap::new(),
        });
    }

    /// Where `path` on `machine` is read on this desktop: where it is on this
    /// machine, and its link on a saved one.
    pub fn local(cx: &App, machine: Machine, path: &Path) -> PathBuf {
        match (machine, cx.try_global::<Self>()) {
            (Machine::Saved(id), Some(mirror)) => mirror.blobs.files(id).join(relative(path)),
            _ => path.to_path_buf(),
        }
    }

    /// The machine and the path there that `local` is the link of; `None`
    /// for a path on this machine.
    pub fn remote(cx: &App, local: &Path) -> Option<(HostId, PathBuf)> {
        let rest = local
            .strip_prefix(cx.try_global::<Self>()?.blobs.dir())
            .ok()?;
        let mut parts = rest.components();
        let id = parts.next()?.as_os_str().to_str()?.parse().ok()?;
        let path = Self::local(cx, Machine::Saved(id), Path::new("/"));
        let rest = local.strip_prefix(path).ok()?;
        let mut path = PathBuf::from("/");
        for part in rest.components() {
            match part {
                Component::Normal(name) => path.push(name),
                Component::ParentDir => {
                    path.pop();
                }
                _ => {}
            }
        }
        Some((id, path))
    }

    /// Track the path `local` is the link of, while what this answers is
    /// held; `None` for a path on this machine.
    pub fn track(cx: &mut App, local: &Path) -> Option<Entity<Tracked>> {
        let (id, path) = Self::remote(cx, local)?;
        let held = cx
            .global::<Self>()
            .machines
            .get(&id)
            .and_then(|held| held.tracked.get(&path))
            .and_then(WeakEntity::upgrade);
        if let Some(tracked) = held {
            return Some(tracked);
        }
        let tracked = cx.new(|cx| {
            cx.on_release(|tracked: &mut Tracked, cx| {
                Self::untracked(cx, tracked.machine, tracked.path.clone())
            })
            .detach();
            Tracked {
                machine: id,
                path: path.clone(),
                ready: false,
                landed: 0,
                waiting: Vec::new(),
            }
        });
        cx.global_mut::<Self>()
            .machines
            .entry(id)
            .or_default()
            .tracked
            .insert(path.clone(), tracked.downgrade());
        Host::call(
            cx,
            Machine::Saved(id),
            files::Request::track { path: path.clone() },
        )
        .detach();
        Self::relink(cx, id, &path, true);
        Some(tracked)
    }

    /// What names the content of the files under the directory `local` is the
    /// link of; `None` until each is linked as its machine last reported it.
    pub fn version(cx: &App, local: &Path) -> Option<String> {
        let (id, path) = Self::remote(cx, local)?;
        let held = cx.global::<Self>().machines.get(&id)?;
        let mut files = held
            .reported
            .iter()
            .find(|(tracked, _)| path.starts_with(tracked))?
            .1
            .iter()
            .filter_map(|file| Some((file.path.strip_prefix(&path).ok()?, &file.hash)))
            .map(|(name, hash)| {
                (held.linked.get(&local.join(name)) == Some(hash)).then_some((name, hash))
            })
            .collect::<Option<Vec<_>>>()?;
        files.sort_unstable();
        (!files.is_empty()).then(|| artifact::project::version(format!("{files:?}").as_bytes()))
    }

    /// Let go of `path` on machine `id`: its links are removed, and those of
    /// the paths still tracked over or under it made again.
    fn untracked(cx: &mut App, id: HostId, path: PathBuf) {
        let local = Self::local(cx, Machine::Saved(id), &path);
        let mirror = cx.global_mut::<Self>();
        let Some(held) = mirror.machines.get_mut(&id) else {
            return;
        };
        if held
            .tracked
            .get(&path)
            .is_some_and(|tracked| tracked.upgrade().is_none())
        {
            held.tracked.remove(&path);
        }
        held.linked.retain(|linked, _| !linked.starts_with(&local));
        let _ = std::fs::remove_dir_all(&local).or_else(|_| std::fs::remove_file(&local));
        let others: Vec<PathBuf> = held
            .tracked
            .keys()
            .filter(|other| other.starts_with(&path) || path.starts_with(other))
            .cloned()
            .collect();
        Host::call(cx, Machine::Saved(id), files::Request::untrack { path }).detach();
        for other in others {
            Self::relink(cx, id, &other, false);
        }
    }

    /// Take the files machine `id` reported under `path`.
    pub fn hashed(cx: &mut App, id: HostId, path: PathBuf, files: Vec<Hashed>) {
        let held = cx.global_mut::<Self>().machines.entry(id).or_default();
        held.reported.insert(path.clone(), files);
        if held.tracked.contains_key(&path) {
            Self::relink(cx, id, &path, true);
        }
    }

    /// Take what machine `id` tracks as it was followed, and track again
    /// each path it no longer does.
    pub fn snapshot(cx: &mut App, id: HostId, tracked: Vec<(PathBuf, Vec<Hashed>)>) {
        let reported: HashSet<PathBuf> = tracked.iter().map(|(path, _)| path.clone()).collect();
        for (path, files) in tracked {
            Self::hashed(cx, id, path, files);
        }
        let lost: Vec<PathBuf> = cx
            .global::<Self>()
            .machines
            .get(&id)
            .map(|held| {
                held.tracked
                    .keys()
                    .filter(|path| !reported.contains(*path))
                    .cloned()
                    .collect()
            })
            .unwrap_or_default();
        for path in lost {
            Host::call(cx, Machine::Saved(id), files::Request::track { path }).detach();
        }
    }

    /// Machine `id` connected: fetch what is missing under every path
    /// tracked.
    pub fn connected(cx: &mut App, id: HostId) {
        let tracked: Vec<PathBuf> = cx
            .global::<Self>()
            .machines
            .get(&id)
            .map(|held| held.tracked.keys().cloned().collect())
            .unwrap_or_default();
        for path in tracked {
            Self::relink(cx, id, &path, false);
        }
    }

    /// Forget machine `id`, and remove its blobs and links.
    pub fn remove(cx: &mut App, id: HostId) {
        let mirror = cx.global_mut::<Self>();
        mirror.machines.remove(&id);
        mirror.blobs.remove(id);
    }

    /// Link each file reported under `path` whose blob is held and queue the
    /// rest to be fetched; with `prune`, remove the links under it the
    /// machine no longer reports. Then tell the paths tracked over the files
    /// linked.
    fn relink(cx: &mut App, id: HostId, path: &Path, prune: bool) {
        let root = Self::local(cx, Machine::Saved(id), path);
        let files: HashMap<PathBuf, Hashed> = {
            let mirror = cx.global::<Self>();
            let Some(files) = mirror
                .machines
                .get(&id)
                .and_then(|held| held.reported.get(path))
            else {
                return;
            };
            files
                .iter()
                .map(|file| {
                    (
                        Self::local(cx, Machine::Saved(id), &file.path),
                        file.clone(),
                    )
                })
                .collect()
        };
        let mut landed = Vec::new();
        let mirror = cx.global_mut::<Self>();
        let held = mirror.machines.entry(id).or_default();
        if prune {
            let gone: Vec<PathBuf> = held
                .linked
                .keys()
                .filter(|linked| linked.starts_with(&root) && !files.contains_key(*linked))
                .cloned()
                .collect();
            for gone in gone {
                let _ = std::fs::remove_file(&gone);
                held.linked.remove(&gone);
                landed.push(gone);
            }
        }
        for (local, file) in &files {
            if held.linked.get(local) == Some(&file.hash) {
                continue;
            }
            if mirror.blobs.has(id, &file.hash) {
                if mirror.blobs.link(id, &file.hash, local).is_ok() {
                    held.linked.insert(local.clone(), file.hash.clone());
                    landed.push(local.clone());
                }
            } else if !held.fetching.contains(&file.hash)
                && !held.queue.iter().any(|queued| queued.hash == file.hash)
            {
                held.queue.push_back(file.clone());
            }
        }
        for local in &landed {
            gpui::ImageSource::from(local.clone()).remove_asset(cx);
        }
        Self::tell(cx, id, path, &landed);
        Self::pump(cx, id);
    }

    /// Say to each path tracked over or under `path` whether it is ready,
    /// and which of them `landed`, the links made or removed here, are
    /// under.
    fn tell(cx: &mut App, id: HostId, path: &Path, landed: &[PathBuf]) {
        let mirror = cx.global::<Self>();
        let Some(held) = mirror.machines.get(&id) else {
            return;
        };
        let told: Vec<(Entity<Tracked>, bool, bool)> = held
            .tracked
            .iter()
            .filter(|(tracked, _)| tracked.starts_with(path) || path.starts_with(tracked))
            .filter_map(|(tracked, entity)| {
                let ready = held.reported.get(tracked).is_some_and(|files| {
                    files.iter().all(|file| {
                        held.linked
                            .get(&Self::local(cx, Machine::Saved(id), &file.path))
                            == Some(&file.hash)
                    })
                });
                let local = Self::local(cx, Machine::Saved(id), tracked);
                let under = landed.iter().any(|landed| landed.starts_with(&local));
                Some((entity.upgrade()?, ready, under))
            })
            .collect();
        for (tracked, ready, under) in told {
            tracked.update(cx, |tracked, cx| {
                if tracked.ready == ready && !under {
                    return;
                }
                tracked.ready = ready;
                if under {
                    tracked.landed += 1;
                }
                if ready {
                    for waiting in tracked.waiting.drain(..) {
                        let _ = waiting.send(());
                    }
                }
                cx.notify();
            });
        }
    }

    /// Start fetching what is queued for machine `id`, while it is
    /// connected.
    fn pump(cx: &mut App, id: HostId) {
        if !Host::connected(cx, Machine::Saved(id)) {
            return;
        }
        loop {
            let mirror = cx.global_mut::<Self>();
            let Some(held) = mirror.machines.get_mut(&id) else {
                return;
            };
            if held.fetching.len() >= FETCHES {
                return;
            }
            let Some(file) = held.queue.pop_front() else {
                return;
            };
            if held.fetching.contains(&file.hash) || mirror.blobs.has(id, &file.hash) {
                continue;
            }
            held.fetching.insert(file.hash.clone());
            let part = mirror.blobs.part(id, &file.hash);
            let blob = mirror.blobs.path(id, &file.hash);
            cx.spawn(async move |cx| {
                let fetched = Self::fetch(id, &file, part, blob, cx).await;
                cx.update(|cx| Self::fetched(cx, id, &file.hash, fetched.is_ok()));
            })
            .detach();
        }
    }

    /// Read `file` off machine `id` a chunk at a time into `part`, and once
    /// its bytes hash as reported, make it the blob at `blob`.
    async fn fetch(
        id: HostId,
        file: &Hashed,
        part: PathBuf,
        blob: PathBuf,
        cx: &mut AsyncApp,
    ) -> anyhow::Result<()> {
        let made = part.clone();
        cx.background_spawn(async move {
            if let Some(dir) = made.parent() {
                std::fs::create_dir_all(dir)?;
            }
            std::fs::File::create(&made).map(drop)
        })
        .await?;
        let mut offset = 0;
        loop {
            let path = file.path.clone();
            let answer: oneshot::Receiver<file::Event> = cx.update(|cx| {
                Host::ask(cx, Machine::Saved(id), move |ticket| files::Request::read {
                    path,
                    offset,
                    ticket,
                })
            });
            let file::Event::Read { read, .. } = answer.await? else {
                bail!("not a read");
            };
            let chunk = read.map_err(anyhow::Error::msg)?;
            let length = chunk.bytes.len() as u64;
            let writing = part.clone();
            cx.background_spawn(async move {
                std::fs::OpenOptions::new()
                    .append(true)
                    .open(&writing)?
                    .write_all(&chunk.bytes)
            })
            .await?;
            offset += length;
            if length == 0 || offset >= chunk.total {
                break;
            }
        }
        let hash = file.hash.clone();
        cx.background_spawn(async move {
            let read = artifact::project::version_of(std::fs::File::open(&part)?)?;
            if read != hash {
                let _ = std::fs::remove_file(&part);
                bail!("the file changed while it was fetched");
            }
            std::fs::rename(&part, &blob)?;
            Ok(())
        })
        .await
    }

    /// The blob of `hash` from machine `id` was fetched, or failed to be:
    /// hold it, and link it under every path tracked.
    fn fetched(cx: &mut App, id: HostId, hash: &str, fetched: bool) {
        let mirror = cx.global_mut::<Self>();
        let Some(held) = mirror.machines.get_mut(&id) else {
            return;
        };
        held.fetching.remove(hash);
        if fetched {
            let pinned: HashSet<(HostId, String)> = mirror
                .machines
                .iter()
                .flat_map(|(machine, held)| {
                    held.tracked.keys().flat_map(move |path| {
                        held.reported
                            .get(path)
                            .into_iter()
                            .flatten()
                            .map(move |file| (*machine, file.hash.clone()))
                    })
                })
                .collect();
            mirror.blobs.add(id, hash, &pinned);
            let wanting: Vec<PathBuf> = mirror
                .machines
                .get(&id)
                .map(|held| {
                    held.tracked
                        .keys()
                        .filter(|path| {
                            held.reported
                                .get(*path)
                                .is_some_and(|files| files.iter().any(|file| file.hash == hash))
                        })
                        .cloned()
                        .collect()
                })
                .unwrap_or_default();
            for path in wanting {
                Self::relink(cx, id, &path, false);
            }
        }
        Self::pump(cx, id);
    }
}

impl Tracked {
    /// Answered once it is [`Self::ready`].
    pub fn ready(&mut self) -> oneshot::Receiver<()> {
        let (ready, answer) = oneshot::channel();
        if self.ready {
            let _ = ready.send(());
        } else {
            self.waiting.push(ready);
        }
        answer
    }
}

/// `path` without its root, to be joined under another directory.
fn relative(path: &Path) -> PathBuf {
    path.components()
        .filter(|part| !matches!(part, Component::RootDir | Component::Prefix(_)))
        .collect()
}

#[cfg(test)]
#[path = "../../../tests/unit/mirror.rs"]
mod tests;

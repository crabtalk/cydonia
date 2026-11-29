//! The project files the right panel lists and edits, behind one [`Files`]
//! the app holds: the filesystem with the `desktop` feature, a tree held in
//! memory without it. A test installs a [`Memory`] of its own, whose watches
//! knock only when the test writes through it.

use bezel::gpui::{App, Global};
use std::{
    collections::BTreeMap,
    io,
    path::{Path, PathBuf},
    sync::{
        Arc, LazyLock, Mutex,
        atomic::{AtomicU64, Ordering},
    },
    time::{Duration, SystemTime},
};

pub const TEXT_LIMIT: u64 = 256 * 1024;

/// This build's files, for an app that installs none.
static HERE: LazyLock<Arc<dyn Files>> = LazyLock::new(|| Arc::new(Here::default()));

/// Where this build's project files are.
pub type Here = Disk;

/// When a file last changed and how long it is: what tells a reread from a
/// knock that changed nothing.
pub type Stamp = (SystemTime, u64);

/// Project files, read and written.
pub trait Files: Send + Sync {
    /// What is directly under `path`, each as whether it is a directory and
    /// where it is.
    fn read_dir(&self, path: &Path) -> io::Result<Vec<(bool, PathBuf)>>;

    /// The file's bytes: at most `limit + 1` of them, so a read longer than
    /// `limit` says the file is.
    fn read(&self, path: &Path, limit: u64) -> io::Result<Vec<u8>>;

    fn read_text(&self, path: &Path) -> anyhow::Result<String> {
        let bytes = self.read(path, TEXT_LIMIT)?;
        anyhow::ensure!(
            bytes.len() as u64 <= TEXT_LIMIT,
            "Files larger than 256 KiB must be opened externally"
        );
        anyhow::ensure!(
            !bytes.contains(&0),
            "Binary files must be opened externally"
        );
        Ok(String::from_utf8(bytes)?)
    }

    fn resolve(&self, path: &Path) -> PathBuf {
        path.to_path_buf()
    }

    /// The file's [`Stamp`], or `None` where there is no file.
    fn stamp(&self, path: &Path) -> Option<Stamp>;

    /// Call `knock` whenever the file at `path` may have changed, for as long
    /// as the answer is held.
    fn watch(
        &self,
        _path: &Path,
        _knock: Box<dyn Fn() + Send>,
    ) -> Option<artifact::project::Watching> {
        None
    }

    /// Call `knock` with the paths that moved whenever something under `root`
    /// may have changed, an empty list where the platform could not say
    /// which, for as long as the answer is held. The paths are under
    /// [`Self::resolve`] of `root`.
    fn watch_tree(
        &self,
        _root: &Path,
        _knock: Box<dyn Fn(Vec<PathBuf>) + Send>,
    ) -> Option<artifact::project::Watching> {
        None
    }

    /// Put `bytes` where `path` is. `check` runs before the file is replaced;
    /// an error from it, or a failed write, leaves the file as it was.
    fn replace(
        &self,
        path: &Path,
        bytes: &[u8],
        check: Box<dyn FnOnce() -> io::Result<()> + '_>,
    ) -> io::Result<()>;
}

/// The [`Files`] the app installed.
struct Installed(Arc<dyn Files>);
impl Global for Installed {}

impl dyn Files {
    /// The files the app works on: what [`Self::install`] put in place, or
    /// this build's [`Here`].
    pub fn global(cx: &App) -> Arc<dyn Files> {
        cx.try_global::<Installed>()
            .map_or_else(|| HERE.clone(), |installed| installed.0.clone())
    }

    pub fn install(files: Arc<dyn Files>, cx: &mut App) {
        cx.set_global(Installed(files));
    }
}

#[derive(Default)]
pub struct Disk;

impl Files for Disk {
    fn read_dir(&self, path: &Path) -> io::Result<Vec<(bool, PathBuf)>> {
        std::fs::read_dir(path)?
            .map(|entry| {
                let entry = entry?;
                Ok((entry.file_type()?.is_dir(), entry.path()))
            })
            .collect()
    }

    fn read(&self, path: &Path, limit: u64) -> io::Result<Vec<u8>> {
        use std::io::Read as _;
        if !std::fs::metadata(path)?.is_file() {
            return Err(io::Error::other("Choose a regular file"));
        }
        let mut bytes = Vec::new();
        std::fs::File::open(path)?
            .take(limit + 1)
            .read_to_end(&mut bytes)?;
        Ok(bytes)
    }

    fn resolve(&self, path: &Path) -> PathBuf {
        path.canonicalize().unwrap_or_else(|_| {
            path.parent()
                .and_then(|parent| parent.canonicalize().ok())
                .zip(path.file_name())
                .map_or_else(|| path.to_path_buf(), |(parent, name)| parent.join(name))
        })
    }

    fn stamp(&self, path: &Path) -> Option<Stamp> {
        let meta = std::fs::metadata(path).ok()?;
        Some((meta.modified().ok()?, meta.len()))
    }

    fn watch(
        &self,
        path: &Path,
        knock: Box<dyn Fn() + Send>,
    ) -> Option<artifact::project::Watching> {
        use notify::{RecursiveMode, Watcher as _};
        let path = self.resolve(path);
        let parent = path.parent()?;
        let watched = parent.ancestors().find(|dir| dir.is_dir())?;
        let settled = watched == parent;
        let target = path.clone();
        let mut watcher =
            notify::recommended_watcher(move |event: notify::Result<notify::Event>| match event {
                Ok(event)
                    if !event.kind.is_access()
                        && (event.paths.is_empty()
                            || event
                                .paths
                                .iter()
                                .any(|path| path == &target || target.starts_with(path))) =>
                {
                    knock()
                }
                Err(_) => knock(),
                _ => {}
            })
            .ok()?;
        watcher.watch(watched, RecursiveMode::NonRecursive).ok()?;
        Some(artifact::project::Watching::new(settled, watcher))
    }

    fn watch_tree(
        &self,
        root: &Path,
        knock: Box<dyn Fn(Vec<PathBuf>) + Send>,
    ) -> Option<artifact::project::Watching> {
        use notify::{RecursiveMode, Watcher as _};
        let mut watcher =
            notify::recommended_watcher(move |event: notify::Result<notify::Event>| match event {
                Ok(event) if event.need_rescan() => knock(Vec::new()),
                Ok(event) if !event.kind.is_access() => knock(event.paths),
                Ok(_) => {}
                Err(_) => knock(Vec::new()),
            })
            .ok()?;
        watcher
            .watch(&self.resolve(root), RecursiveMode::Recursive)
            .ok()?;
        Some(artifact::project::Watching::new(true, watcher))
    }

    fn replace(
        &self,
        path: &Path,
        bytes: &[u8],
        check: Box<dyn FnOnce() -> io::Result<()> + '_>,
    ) -> io::Result<()> {
        artifact::fs::save_checked(path, bytes, check)
    }
}

/// Files held in memory. A write through [`Memory::write`],
/// [`Memory::remove`] or [`Files::replace`] knocks every watch on that path
/// before it returns, on the thread that wrote.
#[derive(Default)]
pub struct Memory {
    files: Mutex<BTreeMap<PathBuf, (Vec<u8>, u64)>>,
    watches: Watches,
    /// Counts writes and watches alike: a file's count is its stamp's time,
    /// and a watch's is what its guard removes it by.
    next: AtomicU64,
}

impl Memory {
    /// Put `bytes` at `path`, as something other than the app would.
    pub fn write(&self, path: &Path, bytes: &[u8]) {
        let count = self.next.fetch_add(1, Ordering::Relaxed);
        self.files
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .insert(path.to_owned(), (bytes.to_vec(), count));
        self.knock(path);
    }

    /// Take the file at `path` away, as something other than the app would.
    pub fn remove(&self, path: &Path) {
        self.files
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .remove(path);
        self.knock(path);
    }

    fn knock(&self, path: &Path) {
        let watches = self
            .watches
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        for (_, watched, knock) in watches.iter() {
            match knock {
                Knock::File(knock) if watched == path => knock(),
                Knock::Tree(knock) if path.starts_with(watched) => knock(vec![path.to_owned()]),
                _ => {}
            }
        }
    }

    fn add(&self, path: &Path, knock: Knock) -> Option<artifact::project::Watching> {
        let id = self.next.fetch_add(1, Ordering::Relaxed);
        self.watches
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .push((id, path.to_owned(), knock));
        Some(artifact::project::Watching::new(
            true,
            Unwatch {
                watches: self.watches.clone(),
                id,
            },
        ))
    }
}

impl Files for Memory {
    /// `.` and `..` taken out by the names alone: there are no links here to
    /// follow.
    fn resolve(&self, path: &Path) -> PathBuf {
        let mut resolved = PathBuf::new();
        for part in path.components() {
            match part {
                std::path::Component::CurDir => {}
                std::path::Component::ParentDir => {
                    resolved.pop();
                }
                part => resolved.push(part),
            }
        }
        resolved
    }

    fn read_dir(&self, path: &Path) -> io::Result<Vec<(bool, PathBuf)>> {
        let files = self
            .files
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let mut found: Vec<(bool, PathBuf)> = Vec::new();
        for file in files.keys() {
            let Ok(rest) = file.strip_prefix(path) else {
                continue;
            };
            let mut parts = rest.components();
            let Some(first) = parts.next() else {
                continue;
            };
            let child = path.join(first);
            let directory = parts.next().is_some();
            if !found.iter().any(|(_, seen)| *seen == child) {
                found.push((directory, child));
            }
        }
        match found.is_empty() {
            true => Err(io::ErrorKind::NotFound.into()),
            false => Ok(found),
        }
    }

    fn read(&self, path: &Path, limit: u64) -> io::Result<Vec<u8>> {
        let files = self
            .files
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let (bytes, _) = files.get(path).ok_or(io::ErrorKind::NotFound)?;
        Ok(bytes[..bytes.len().min(limit as usize + 1)].to_vec())
    }

    fn stamp(&self, path: &Path) -> Option<Stamp> {
        let files = self
            .files
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let (bytes, count) = files.get(path)?;
        Some((
            SystemTime::UNIX_EPOCH + Duration::from_nanos(*count),
            bytes.len() as u64,
        ))
    }

    fn watch(
        &self,
        path: &Path,
        knock: Box<dyn Fn() + Send>,
    ) -> Option<artifact::project::Watching> {
        self.add(path, Knock::File(knock))
    }

    fn watch_tree(
        &self,
        root: &Path,
        knock: Box<dyn Fn(Vec<PathBuf>) + Send>,
    ) -> Option<artifact::project::Watching> {
        self.add(root, Knock::Tree(knock))
    }

    fn replace(
        &self,
        path: &Path,
        bytes: &[u8],
        check: Box<dyn FnOnce() -> io::Result<()> + '_>,
    ) -> io::Result<()> {
        check()?;
        self.write(path, bytes);
        Ok(())
    }
}

/// The watches a [`Memory`] knocks: each one's id, the path it is on, and
/// what it calls.
type Watches = Arc<Mutex<Vec<(u64, PathBuf, Knock)>>>;

/// What a [`Memory`] watch calls: a file's, when that file is written, or a
/// tree's, with each path written under it.
enum Knock {
    File(Box<dyn Fn() + Send>),
    Tree(Box<dyn Fn(Vec<PathBuf>) + Send>),
}

/// Takes a [`Memory`] watch off when the [`artifact::project::Watching`]
/// holding it goes.
struct Unwatch {
    watches: Watches,
    id: u64,
}

impl Drop for Unwatch {
    fn drop(&mut self) {
        self.watches
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .retain(|(id, _, _)| *id != self.id);
    }
}

#[cfg(test)]
#[path = "../../tests/unit/file_watch.rs"]
mod tests;

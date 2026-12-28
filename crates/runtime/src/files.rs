//! What the runtime reads of its projects' directories: git, file trees,
//! directories, the skills the agents read, the files under a tracked path
//! with their content hashes and a file's bytes, on the files thread, and the
//! watches on those directories. Each answer, and each change a watch sees,
//! waits for [`Runtime::poll`], and [`Runtime::waker`] is notified when it
//! arrives.

use crate::{
    Runtime, git,
    worker::{Answers, Worker},
};
use notify::{RecommendedWatcher, RecursiveMode, Watcher as _};
use protocol::{
    file::{self, Change, Chunk, Directories, Entry, Event, Hashed, Snapshot, Tree},
    files::Handler,
};
use skills::{Harness, Skill};
use std::{
    collections::{HashMap, HashSet},
    io::{Read as _, Seek as _, SeekFrom},
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
    time::SystemTime,
};
use tokio::sync::Notify;

/// The directory of a project's own files, which a watch leaves out.
const CYDONIA_DIR: &str = ".cydonia";
/// How many entries a tree read reads at most.
const TREE_LIMIT: usize = 20_000;
/// How many directories down a tree read goes at most.
const TREE_DEPTH: usize = 64;
/// How many bytes a `read` answers at most.
const CHUNK: u64 = 1 << 20;

/// The files thread, what it and the watches answered, and the watches.
pub(crate) struct Files {
    thread: Worker,
    answers: Answers<Event>,
    /// Each directory watched, as `watch` was given it, with how many
    /// watches are on it.
    watches: HashMap<PathBuf, (usize, RecommendedWatcher)>,
    /// Each path tracked, as `track` was given it.
    tracks: HashMap<PathBuf, Track>,
    hashes: Arc<Mutex<Hashes>>,
}

/// Each file hashed under a tracked path, with the modification time and
/// length it was hashed at.
type Hashes = HashMap<PathBuf, (SystemTime, u64, String)>;

/// A tracked path.
struct Track {
    /// How many tracks are on it.
    count: usize,
    /// The files under it, as last hashed.
    files: Vec<Hashed>,
    /// The directory watched for it, outside a project's `.cydonia/`.
    watched: Option<PathBuf>,
}

impl Files {
    pub(crate) fn start(wake: Arc<Notify>) -> Self {
        Self {
            thread: Worker::start("cydonia-files"),
            answers: Answers::new(wake),
            watches: HashMap::new(),
            tracks: HashMap::new(),
            hashes: Arc::default(),
        }
    }

    /// A recursive watch on `root`, sending what changes outside its
    /// `.cydonia/`.
    fn watcher(&self, root: &Path) -> Option<RecommendedWatcher> {
        let (sender, wake) = (self.answers.sender.clone(), self.answers.wake.clone());
        let reported = root.to_path_buf();
        // FSEvents reports real paths.
        let own = std::fs::canonicalize(root)
            .unwrap_or_else(|_| root.to_path_buf())
            .join(CYDONIA_DIR);
        let lost = root.join(CYDONIA_DIR);
        let mut watcher =
            notify::recommended_watcher(move |event: notify::Result<notify::Event>| {
                let paths = match event {
                    Ok(event) if event.kind.is_access() => return,
                    Ok(event) if !event.need_rescan() && !event.paths.is_empty() => event
                        .paths
                        .into_iter()
                        .filter(|path| !path.starts_with(&own) && !path.starts_with(&lost))
                        .collect(),
                    _ => vec![reported.clone()],
                };
                if paths.is_empty() {
                    return;
                }
                let _ = sender.send(Event::Changed {
                    root: reported.clone(),
                    paths,
                });
                wake.notify_one();
            })
            .ok()?;
        watcher.watch(root, RecursiveMode::Recursive).ok()?;
        Some(watcher)
    }
}

impl Runtime {
    /// Block until the files thread and the lookups thread have run everything
    /// asked of them so far. What they answered waits for [`Runtime::poll`].
    pub fn settle_files(&self) {
        self.files.thread.settle();
        self.lookups.settle();
    }

    /// Put what the files thread and the watches answered in the outbox,
    /// keeping each tracked path's files, and hash again the tracked paths
    /// whose watch saw a change.
    pub(crate) fn take_files(&mut self) {
        let answered: Vec<Event> = self.files.answers.take().collect();
        let mut roots = HashSet::new();
        for event in &answered {
            match event {
                Event::Hashed { path, files } => {
                    if let Some(track) = self.files.tracks.get_mut(path) {
                        track.files = files.clone();
                    }
                }
                Event::Changed { root, .. } => {
                    roots.insert(root.clone());
                }
                _ => {}
            }
        }
        self.outbox.files.extend(answered);
        // A watch reports the paths the filesystem resolved, not the ones
        // tracked: a track is hashed again on any change its watch saw.
        for (path, track) in &self.files.tracks {
            if track
                .watched
                .as_ref()
                .is_some_and(|dir| roots.contains(dir))
            {
                self.files.hash(path.clone());
            }
        }
    }

    /// Hash again each tracked path under or over one of `changed`, as a
    /// project's `.cydonia/` watch names them.
    pub(crate) fn rehash(&self, changed: &[PathBuf]) {
        for path in self.files.tracks.keys() {
            if changed
                .iter()
                .any(|changed| changed.starts_with(path) || path.starts_with(changed))
            {
                self.files.hash(path.clone());
            }
        }
    }
}

impl Files {
    /// Hash the files under `path` on the files thread, answered as
    /// [`Event::Hashed`].
    fn hash(&self, path: PathBuf) {
        let hashes = self.hashes.clone();
        self.answers.answer_on(&self.thread, move || Event::Hashed {
            files: hash_under(&path, &hashes),
            path,
        });
    }
}

/// Blocking: every file under `path`, or `path` itself where it is a file,
/// by path, each hashed again only where its modification time or length
/// moved since `hashes` took it. A link to a directory is never followed. At
/// most [`TREE_LIMIT`] are read.
fn hash_under(path: &Path, hashes: &Mutex<Hashes>) -> Vec<Hashed> {
    let mut files = Vec::new();
    let mut pending = vec![path.to_path_buf()];
    let mut remaining = TREE_LIMIT;
    while let Some(at) = pending.pop() {
        if remaining == 0 {
            break;
        }
        remaining -= 1;
        let Ok(kind) = std::fs::symlink_metadata(&at) else {
            continue;
        };
        if kind.is_dir() {
            if let Ok(entries) = std::fs::read_dir(&at) {
                pending.extend(entries.flatten().map(|entry| entry.path()));
            }
            continue;
        }
        let Ok(meta) = std::fs::metadata(&at) else {
            continue;
        };
        if !meta.is_file() {
            continue;
        }
        let modified = meta.modified().unwrap_or(SystemTime::UNIX_EPOCH);
        let held = hashes
            .lock()
            .unwrap()
            .get(&at)
            .filter(|(time, size, _)| *time == modified && *size == meta.len())
            .map(|(_, _, hash)| hash.clone());
        let hash = match held {
            Some(hash) => hash,
            None => {
                let Ok(hash) = std::fs::File::open(&at).and_then(artifact::project::version_of)
                else {
                    continue;
                };
                hashes
                    .lock()
                    .unwrap()
                    .insert(at.clone(), (modified, meta.len(), hash.clone()));
                hash
            }
        };
        files.push(Hashed {
            path: at,
            size: meta.len(),
            hash,
        });
    }
    files.sort_by(|a, b| a.path.cmp(&b.path));
    files
}

/// Blocking: at most [`CHUNK`] bytes of the file at `path` from `offset`.
fn read_chunk(path: &Path, offset: u64) -> std::io::Result<Chunk> {
    let mut file = std::fs::File::open(path)?;
    let total = file.metadata()?.len();
    file.seek(SeekFrom::Start(offset))?;
    let mut bytes = Vec::new();
    file.take(CHUNK).read_to_end(&mut bytes)?;
    Ok(Chunk { bytes, total })
}

/// Blocking: the rows of the tree under `root`, as [`Handler::tree`] has
/// them. A link to a directory is listed and never followed.
fn read_tree(root: &Path, expanded: &HashSet<PathBuf>, query: &str) -> std::io::Result<Tree> {
    fn visit(
        path: &Path,
        expanded: &HashSet<PathBuf>,
        query: &str,
        depth: usize,
        remaining: &mut usize,
        rows: &mut Vec<Entry>,
    ) -> std::io::Result<()> {
        let mut entries = Vec::new();
        for entry in std::fs::read_dir(path)? {
            if *remaining == 0 {
                break;
            }
            *remaining -= 1;
            let entry = entry?;
            entries.push((entry.file_type()?.is_dir(), entry.path()));
        }
        entries.sort_by(|a, b| {
            b.0.cmp(&a.0)
                .then_with(|| a.1.file_name().cmp(&b.1.file_name()))
        });
        for (directory, path) in entries {
            let matches = query.is_empty()
                || path
                    .file_name()
                    .unwrap_or_default()
                    .to_string_lossy()
                    .to_lowercase()
                    .contains(query);
            if matches {
                rows.push(Entry {
                    path: path.clone(),
                    directory,
                    depth: if query.is_empty() { depth } else { 0 },
                });
            }
            if directory
                && *remaining > 0
                && depth < TREE_DEPTH
                && (!query.is_empty() || expanded.contains(&path))
            {
                visit(&path, expanded, query, depth + 1, remaining, rows)?;
            }
        }
        Ok(())
    }
    let mut entries = Vec::new();
    let mut remaining = TREE_LIMIT;
    visit(
        root,
        expanded,
        &query.to_lowercase(),
        0,
        &mut remaining,
        &mut entries,
    )?;
    Ok(Tree {
        entries,
        truncated: remaining == 0,
    })
}

/// Blocking: the directories in `path`, or in the home directory, as
/// [`Handler::directories`] has them, by name.
fn read_directories(path: Option<PathBuf>) -> std::io::Result<Directories> {
    let path = match path {
        Some(path) => path,
        None => dirs::home_dir().ok_or_else(|| std::io::Error::other("no home directory"))?,
    };
    let mut names = Vec::new();
    for entry in std::fs::read_dir(&path)? {
        let entry = entry?;
        let name = entry.file_name().to_string_lossy().into_owned();
        if entry.path().is_dir() {
            names.push(name);
        }
    }
    names.sort_by_key(|name| name.to_lowercase());
    Ok(Directories {
        parent: path.parent().map(Path::to_path_buf),
        path,
        names,
    })
}

impl Handler for Runtime {
    fn status(&mut self, cwd: PathBuf, ticket: u64) {
        self.files
            .answers
            .answer_on(&self.files.thread, move || Event::Status {
                ticket,
                repository: git::status(&cwd).map_err(|error| error.to_string()),
            });
    }

    fn diff(&mut self, root: PathBuf, change: Change, sources: bool, ticket: u64) {
        self.files
            .answers
            .answer_on(&self.files.thread, move || Event::Diff {
                ticket,
                diff: git::diff(&root, &change, sources).map_err(|error| error.to_string()),
            });
    }

    fn tree(&mut self, root: PathBuf, expanded: Vec<PathBuf>, query: String, ticket: u64) {
        self.files.answers.answer_on(&self.files.thread, move || {
            let expanded = expanded.into_iter().collect();
            Event::Tree {
                ticket,
                tree: read_tree(&root, &expanded, &query).map_err(|error| error.to_string()),
            }
        });
    }

    fn directories(&mut self, path: Option<PathBuf>, ticket: u64) {
        self.files
            .answers
            .answer_on(&self.files.thread, move || Event::Directories {
                ticket,
                directories: read_directories(path).map_err(|error| error.to_string()),
            });
    }

    fn watch(&mut self, root: PathBuf) {
        if let Some((count, _)) = self.files.watches.get_mut(&root) {
            *count += 1;
            return;
        }
        if let Some(watcher) = self.files.watcher(&root) {
            self.files.watches.insert(root, (1, watcher));
        }
    }

    fn unwatch(&mut self, root: PathBuf) {
        if let Some((count, _)) = self.files.watches.get_mut(&root) {
            *count -= 1;
            if *count == 0 {
                self.files.watches.remove(&root);
            }
        }
    }

    fn track(&mut self, path: PathBuf) {
        if let Some(track) = self.files.tracks.get_mut(&path) {
            track.count += 1;
            self.files.hash(path);
            return;
        }
        let watched = (!path
            .components()
            .any(|part| part.as_os_str() == CYDONIA_DIR))
        .then(|| {
            if path.is_dir() {
                path.clone()
            } else {
                path.parent()
                    .map_or_else(|| path.clone(), Path::to_path_buf)
            }
        });
        if let Some(dir) = &watched {
            Handler::watch(self, dir.clone());
        }
        self.files.tracks.insert(
            path.clone(),
            Track {
                count: 1,
                files: Vec::new(),
                watched,
            },
        );
        self.files.hash(path);
    }

    fn untrack(&mut self, path: PathBuf) {
        let Some(track) = self.files.tracks.get_mut(&path) else {
            return;
        };
        track.count -= 1;
        if track.count > 0 {
            return;
        }
        if let Some(track) = self.files.tracks.remove(&path)
            && let Some(dir) = track.watched
        {
            Handler::unwatch(self, dir);
        }
        let tracks = &self.files.tracks;
        self.files.hashes.lock().unwrap().retain(|file, _| {
            !file.starts_with(&path) || tracks.keys().any(|other| file.starts_with(other))
        });
    }

    fn read(&mut self, path: PathBuf, offset: u64, ticket: u64) {
        self.files
            .answers
            .answer_on(&self.files.thread, move || Event::Read {
                ticket,
                read: read_chunk(&path, offset).map_err(|error| error.to_string()),
            });
    }

    fn write(&mut self, path: PathBuf, bytes: Vec<u8>, over: Option<String>, ticket: u64) {
        self.files
            .answers
            .answer_on(&self.writer, move || Event::Written {
                ticket,
                result: artifact::fs::save_checked(&path, bytes, || match over {
                    Some(over) => {
                        let held = artifact::project::version_of(std::fs::File::open(&path)?)?;
                        match held == over {
                            true => Ok(()),
                            false => Err(std::io::Error::other(file::CHANGED)),
                        }
                    }
                    None => Ok(()),
                })
                .map_err(|error| error.to_string()),
            });
    }

    fn skills(&mut self, harnesses: Vec<Harness>, projects: Vec<PathBuf>, ticket: u64) {
        self.files
            .answers
            .answer_on(&self.files.thread, move || Event::Skills {
                ticket,
                skills: harnesses
                    .into_iter()
                    .flat_map(|harness| harness.scan(&projects))
                    .collect(),
            });
    }

    fn switch_skill(&mut self, skill: Skill, on: bool, ticket: u64) {
        self.files
            .answers
            .answer_on(&self.writer, move || Event::Switched {
                ticket,
                result: skill
                    .set_enabled(on)
                    .map_err(|error| format!("{}: {error:#}", skill.name)),
            });
    }

    fn snapshot(&mut self) -> Snapshot {
        Snapshot {
            watched: self.files.watches.keys().cloned().collect(),
            tracked: self
                .files
                .tracks
                .iter()
                .map(|(path, track)| (path.clone(), track.files.clone()))
                .collect(),
        }
    }
}

//! What the runtime reads of its projects' directories beyond `.cydonia/`:
//! git, file trees, directories and the skills the agents read, on the files
//! thread, and the watches on those directories. Each answer, and each change
//! a watch sees, waits for [`Runtime::poll`], and [`Runtime::waker`] is
//! notified when it arrives.

use crate::{
    Runtime, git,
    worker::{Answers, Worker},
};
use notify::{RecommendedWatcher, RecursiveMode, Watcher as _};
use protocol::{
    file::{Change, Directories, Entry, Event, Tree},
    files::Handler,
};
use skills::{Harness, Skill};
use std::{
    collections::{HashMap, HashSet},
    path::{Path, PathBuf},
    sync::Arc,
};
use tokio::sync::Notify;

/// The directory of a project's own files, which a watch leaves out.
const CYDONIA_DIR: &str = ".cydonia";
/// How many entries a tree read reads at most.
const TREE_LIMIT: usize = 20_000;
/// How many directories down a tree read goes at most.
const TREE_DEPTH: usize = 64;

/// The files thread, what it and the watches answered, and the watches.
pub(crate) struct Files {
    pub(crate) thread: Worker,
    answers: Answers<Event>,
    /// Each directory watched, as `watch` was given it, with how many
    /// watches are on it.
    watches: HashMap<PathBuf, (usize, RecommendedWatcher)>,
}

impl Files {
    pub(crate) fn start(wake: Arc<Notify>) -> Self {
        Self {
            thread: Worker::start("cydonia-files"),
            answers: Answers::new(wake),
            watches: HashMap::new(),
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
    /// Block until the files thread has run everything asked of it so far.
    /// What it answered waits for [`Runtime::poll`].
    pub fn settle_files(&self) {
        self.files.thread.settle();
    }

    /// Put what the files thread and the watches answered in the outbox.
    pub(crate) fn take_files(&mut self) {
        self.outbox.files.extend(self.files.answers.take());
    }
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
        if !name.starts_with('.') && entry.path().is_dir() {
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

    fn snapshot(&mut self) -> Vec<PathBuf> {
        self.files.watches.keys().cloned().collect()
    }
}

//! What a project's directory holds beyond `.cydonia/` as the `files` service
//! carries it: a repository's changes and their patches, a file tree, a
//! directory's directories, and the events that answer each read and say what
//! changed.

use serde::{Deserialize, Serialize};
use skills::Skill;
use std::path::PathBuf;

/// Where in a repository a change is.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Area {
    Staged,
    Unstaged,
    Untracked,
}

impl Area {
    pub fn label(self) -> &'static str {
        match self {
            Self::Staged => "Staged",
            Self::Unstaged => "Unstaged",
            Self::Untracked => "Untracked",
        }
    }
}

/// One changed path, as `git status` reports it. A path is relative to the
/// repository's root, and may not be UTF-8.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Change {
    pub path: PathBuf,
    /// Where a rename or copy came from.
    pub original: Option<PathBuf>,
    pub area: Area,
    /// Git's status letter; `U` for a conflict, `?` for untracked.
    pub status: char,
}

/// A repository and its changes: staged, then unstaged, then untracked, each
/// by path. A conflict is listed once, unstaged.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Repository {
    pub root: PathBuf,
    pub files: Vec<Change>,
}

/// A change's patch, at most 1 MiB of it, and the whole file on each side of
/// it where asked for: `None` for a side that is missing, binary, over 1 MiB
/// or not UTF-8.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Diff {
    pub patch: String,
    pub old: Option<String>,
    pub new: Option<String>,
}

/// One row of a file tree.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Entry {
    pub path: PathBuf,
    pub directory: bool,
    /// How many directories down from the root; 0 for every row a filter
    /// found.
    pub depth: usize,
}

/// A file tree as read: directories first, then by name, each expanded
/// directory's rows after it. At most 20,000 entries are read.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Tree {
    pub entries: Vec<Entry>,
    /// Whether the limit cut the read short.
    pub truncated: bool,
}

/// The directories in one directory, by name.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Directories {
    /// The directory listed, absolute.
    pub path: PathBuf,
    /// The directory it is in; `None` at the root.
    pub parent: Option<PathBuf>,
    /// Hidden directories left out.
    pub names: Vec<String>,
}

/// What a `files` call asked for arriving, or a change under a watched
/// directory.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum Event {
    /// The answer to `status`: `None` outside a repository.
    Status {
        ticket: u64,
        repository: Result<Option<Repository>, String>,
    },
    /// The answer to `diff`.
    Diff {
        ticket: u64,
        diff: Result<Diff, String>,
    },
    /// The answer to `tree`.
    Tree {
        ticket: u64,
        tree: Result<Tree, String>,
    },
    /// The answer to `directories`.
    Directories {
        ticket: u64,
        directories: Result<Directories, String>,
    },
    /// The answer to `skills`.
    Skills { ticket: u64, skills: Vec<Skill> },
    /// The answer to `switch_skill`, once its agent's settings are written.
    Switched {
        ticket: u64,
        result: Result<(), String>,
    },
    /// Something under `root`, as `watch` was given it, changed at `paths`.
    /// `paths` holds `root` itself where the watcher lost track of what.
    Changed { root: PathBuf, paths: Vec<PathBuf> },
}

impl Event {
    /// The ticket of the call it answers; `None` for [`Event::Changed`].
    pub fn ticket(&self) -> Option<u64> {
        match self {
            Self::Status { ticket, .. }
            | Self::Diff { ticket, .. }
            | Self::Tree { ticket, .. }
            | Self::Directories { ticket, .. }
            | Self::Skills { ticket, .. }
            | Self::Switched { ticket, .. } => Some(*ticket),
            Self::Changed { .. } => None,
        }
    }
}

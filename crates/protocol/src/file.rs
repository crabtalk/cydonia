//! What a project's directory holds as the `files` service carries it: a
//! repository's changes and their patches, a file tree, a directory's
//! directories, the files under a tracked path with their content hashes, a
//! file's bytes, and the events that answer each read and say what changed.

use serde::{Deserialize, Serialize};
use skills::Skill;
use std::path::PathBuf;

/// What a write over a file that changed since it was read is refused with.
pub const CHANGED: &str = "File changed on disk. Reload or overwrite to continue.";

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
    pub names: Vec<String>,
}

/// A file under a tracked path, as its bytes were when it was hashed.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Hashed {
    /// Absolute, on the machine.
    pub path: PathBuf,
    pub size: u64,
    /// The sha256 of its bytes, in lowercase hex.
    pub hash: String,
}

/// Bytes of a file from where a `read` asked, and how long the file is.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Chunk {
    /// At most 1 MiB; empty at or past the end.
    #[serde(with = "cupola::wire::bytes::raw")]
    pub bytes: Vec<u8>,
    pub total: u64,
}

/// What the `files` service holds: the directories watched, and each tracked
/// path with the files under it as last hashed.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Snapshot {
    pub watched: Vec<PathBuf>,
    pub tracked: Vec<(PathBuf, Vec<Hashed>)>,
}

/// What a `files` call asked for arriving, or a change under a watched
/// directory or a tracked path.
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
    /// Every file under `path`, as `track` was given it, by path: on the
    /// track, and again after anything under it changed. Empty where
    /// nothing is there.
    Hashed { path: PathBuf, files: Vec<Hashed> },
    /// The answer to `read`.
    Read {
        ticket: u64,
        read: Result<Chunk, String>,
    },
    /// The answer to `write`, once the file is written or refused.
    Written {
        ticket: u64,
        result: Result<(), String>,
    },
}

impl Event {
    /// The ticket of the call it answers; `None` for [`Event::Changed`] and
    /// [`Event::Hashed`].
    pub fn ticket(&self) -> Option<u64> {
        match self {
            Self::Status { ticket, .. }
            | Self::Diff { ticket, .. }
            | Self::Tree { ticket, .. }
            | Self::Directories { ticket, .. }
            | Self::Skills { ticket, .. }
            | Self::Switched { ticket, .. }
            | Self::Read { ticket, .. }
            | Self::Written { ticket, .. } => Some(*ticket),
            Self::Changed { .. } | Self::Hashed { .. } => None,
        }
    }
}

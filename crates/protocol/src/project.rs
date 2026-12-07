//! The projects a machine holds open, the events that say one opened,
//! closed, or had an entry's labels changed, what a search across them
//! found, and the tokens their agents spent.

use artifact::{kind::Kind, label};
use serde::{Deserialize, Serialize};
use std::{ops::Range, path::PathBuf};

/// An open project, as a window lists it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Project {
    /// The directory as it was opened. Its sessions run in it.
    pub path: PathBuf,
    /// The directory's own name, or the whole path where it has none (`/`).
    pub name: String,
}

impl Project {
    pub fn new(path: PathBuf) -> Self {
        let name = path
            .file_name()
            .map(|name| name.to_string_lossy().into_owned())
            .unwrap_or_else(|| path.display().to_string());
        Self { path, name }
    }
}

/// What a `projects` call changed.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Event {
    /// Listed after every project already open.
    Opened(Project),
    Closed(PathBuf),
    /// A label renamed or deleted on every entry of every open project. The
    /// entries carry it through their own events.
    Relabelled(Relabel),
    /// The runtime holds session `session` in `project` on its own: one it
    /// opened for the MCP tools, or one filed there it restored.
    SessionHeld {
        project: PathBuf,
        session: u64,
    },
    /// What a watch saw change under the project's `.cydonia/`, relative to
    /// it, once the directory went quiet; an empty path names everything.
    /// The runtime has read its articles, boards, canvases and designs there
    /// again.
    Changed {
        project: PathBuf,
        paths: Vec<PathBuf>,
    },
    /// The answer to `search`.
    Found {
        ticket: u64,
        found: Vec<Found>,
    },
    /// The answer to `usage`.
    Usage {
        ticket: u64,
        usage: Result<Usage, String>,
    },
}

impl Event {
    /// The ticket of the call it answers; `None` for every event but
    /// [`Event::Found`] and [`Event::Usage`].
    pub fn ticket(&self) -> Option<u64> {
        match self {
            Self::Found { ticket, .. } | Self::Usage { ticket, .. } => Some(*ticket),
            Self::Opened(_)
            | Self::Closed(_)
            | Self::Relabelled(_)
            | Self::SessionHeld { .. }
            | Self::Changed { .. } => None,
        }
    }
}

/// An entry a search found, with its best match: the title where it matched
/// there, else its earliest block.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Found {
    /// The project as it was opened.
    pub root: PathBuf,
    pub kind: Kind,
    pub id: String,
    pub in_title: bool,
    /// Where it matched outside the title: the line holding the match, and
    /// the match's bytes in it.
    pub snippet: Option<(String, Range<usize>)>,
}

/// The tokens the open projects' agents spent over a range of days.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Usage {
    /// The range's dates, `YYYY-MM-DD` in the machine's time zone, oldest
    /// first, today last.
    pub days: Vec<String>,
    /// A row per day and model, ordered by day, then model.
    pub spend: Vec<Spend>,
}

/// One model's tokens on one day.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Spend {
    pub day: String,
    pub model: String,
    pub tokens: Tokens,
}

/// Token counts, as one model request or a sum of them.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Tokens {
    /// Input read uncached.
    pub input: u64,
    pub output: u64,
    pub cache_read: u64,
    pub cache_write: u64,
}

impl std::ops::AddAssign for Tokens {
    fn add_assign(&mut self, other: Self) {
        self.input += other.input;
        self.output += other.output;
        self.cache_read += other.cache_read;
        self.cache_write += other.cache_write;
    }
}

/// A label taken off every entry carrying it, and `to` put on in its place.
/// Onto a label an entry already carries, the two become one.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Relabel {
    pub from: String,
    /// Normalised. `None` deletes the label.
    pub to: Option<String>,
}

impl Relabel {
    /// `labels` relabelled, normalised. `None` where they do not carry `from`.
    pub fn apply(&self, labels: &[String]) -> Option<Vec<String>> {
        if !labels.contains(&self.from) {
            return None;
        }
        Some(label::normalize_all(
            labels
                .iter()
                .filter(|label| **label != self.from)
                .chain(self.to.as_ref()),
        ))
    }
}

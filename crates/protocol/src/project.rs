//! The projects a machine holds open, and the events that say one opened,
//! closed, or had an entry's labels changed.

use artifact::{kind::Kind, label};
use serde::{Deserialize, Serialize};
use std::path::PathBuf;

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
    /// The entry `id` of `kind` in `project` carries exactly `labels`, already
    /// normalised. Sessions, boards, canvases and designs are labelled
    /// through their own events instead.
    Labelled {
        project: PathBuf,
        kind: Kind,
        id: String,
        labels: Vec<String>,
    },
    /// Every entry of every open project carrying the label is to carry the
    /// relabelled set. Sessions, boards, canvases and designs are relabelled
    /// through their own events instead.
    Relabelled(Relabel),
    /// The runtime holds session `session` in `project` on its own: one it
    /// opened for the MCP tools, or one filed there it restored.
    SessionHeld {
        project: PathBuf,
        session: u64,
    },
    /// What a watch saw change under the project's `.cydonia/`, relative to
    /// it, once the directory went quiet; an empty path names everything.
    /// The runtime has read its boards, canvases and designs there again.
    Changed {
        project: PathBuf,
        paths: Vec<PathBuf>,
    },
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

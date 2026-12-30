//! Where a project's entries are under its directory, on the machine the
//! project is on. Nothing here reads or writes the disk.

use crate::{
    article,
    canvas::{self as canvas_artifact},
    design, film,
    kind::Kind,
    project::{fs::component, layout},
};
use anyhow::Result;
use std::path::{Path, PathBuf};

/// Everything cydonia holds for a project lives here: its articles, its
/// sessions, its boards and its database.
pub(crate) const DIR: &str = ".cydonia";

/// Where a project's boards live, a directory each — see [`layout`] — and
/// what the one board a project used to be allowed was called.
pub(crate) const BOARDS: &str = "boards";

/// Where a project's sessions live. One file each, so writing one does not
/// rewrite the rest.
pub(crate) const SESSIONS: &str = "sessions";

/// A project's directory.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Root(PathBuf);

impl Root {
    pub fn new(path: impl Into<PathBuf>) -> Self {
        Self(path.into())
    }

    /// The directory this project is, which is what a session runs in.
    pub fn path(&self) -> &Path {
        &self.0
    }

    /// Where this project's work is kept, whether or not any of it has been
    /// written yet.
    pub fn cydonia(&self) -> PathBuf {
        self.0.join(DIR)
    }

    /// Media that belongs to the project rather than to one article: what a
    /// session's messages carry, and the pictures in articles written before
    /// each held its own `assets/`.
    pub fn assets(&self) -> PathBuf {
        self.cydonia().join("assets")
    }

    pub(crate) fn boards_dir(&self) -> PathBuf {
        self.cydonia().join(BOARDS)
    }

    /// The directory a board of this id is in.
    pub fn board_dir(&self, id: &str) -> PathBuf {
        self.boards_dir().join(id)
    }

    /// The directory a card is — see [`layout`].
    pub fn card_dir(&self, board: &str, card: &str) -> PathBuf {
        self.board_dir(board).join(layout::CARDS).join(card)
    }

    pub fn design_dir(&self, id: &str) -> Result<PathBuf> {
        Ok(self.cydonia().join(design::DIR).join(component(id)?))
    }

    pub fn film_dir(&self, id: &str) -> Result<PathBuf> {
        Ok(self.cydonia().join(film::DIR).join(component(id)?))
    }

    pub fn canvas_file(&self, id: &str) -> Result<PathBuf> {
        Ok(self
            .cydonia()
            .join(canvas_artifact::DIR)
            .join(component(id)?)
            .join(canvas_artifact::FILE))
    }

    pub(crate) fn sessions_dir(&self) -> PathBuf {
        self.cydonia().join(SESSIONS)
    }

    pub(crate) fn session_file(&self, id: &str) -> PathBuf {
        self.sessions_dir().join(format!("{id}.json"))
    }

    /// Holds a file for each app's call in session `id`.
    pub(crate) fn session_apps_dir(&self, id: &str) -> PathBuf {
        self.sessions_dir().join(format!("{id}.apps"))
    }

    /// Whether `dir` is the folder of a document filed here: an article's, a
    /// board's description, or a card's on one of its boards.
    pub fn files(&self, dir: &Path) -> bool {
        let Some(parent) = dir.parent() else {
            return false;
        };
        parent == article::dir(&self.0)
            || parent == self.boards_dir()
            || (parent.file_name().is_some_and(|name| name == layout::CARDS)
                && parent.parent().and_then(Path::parent) == Some(self.boards_dir().as_path()))
    }

    /// Where an entry is: an article's, a board's, a canvas's, a design's or a
    /// film's directory, or a session's file, whether it is there or not. `None` for
    /// an id that is no name, and for a table, whose rows are in the
    /// project's database.
    pub fn place(&self, kind: Kind, id: &str) -> Option<PathBuf> {
        Some(match kind {
            Kind::Article => article::dir(&self.0).join(component(id).ok()?),
            Kind::Board => self.board_dir(component(id).ok()?),
            Kind::Canvas => self.canvas_file(id).ok()?.parent()?.to_path_buf(),
            Kind::Design => self.design_dir(id).ok()?,
            Kind::Film => self.film_dir(id).ok()?,
            Kind::Session => self.session_file(component(id).ok()?),
            Kind::Table | Kind::App => return None,
        })
    }
}

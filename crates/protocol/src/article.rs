//! The articles of the projects a machine holds, as the `articles` service
//! carries them; the changes to an article's markdown a window makes and is
//! asked to make; and the events that say one was listed, changed or removed.

use artifact::article::{comments::Comments, properties::Properties};
use serde::{Deserialize, Serialize};
use std::{ops::Range, path::PathBuf};
use url::Url;

/// An article as the runtime holds it: everything but its markdown.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Held {
    pub id: String,
    pub number: Option<u64>,
    pub properties: Properties,
    /// When its markdown was last written, in milliseconds.
    pub touched: u128,
    /// When it was made, in milliseconds, where that is known.
    pub created: Option<u128>,
    pub cover: Option<Url>,
}

/// One project's articles.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Shelf {
    pub project: PathBuf,
    /// Most recently written first, as listed when the project was read.
    pub articles: Vec<Held>,
}

/// A replacement in an article's markdown: bytes `range` give way to `text`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Edit {
    pub range: Range<usize>,
    pub text: String,
}

impl Edit {
    /// The one replacement that turns `before` into `after`, leaving out what
    /// they share at either end. `None` where they are equal.
    pub fn between(before: &str, after: &str) -> Option<Self> {
        if before == after {
            return None;
        }
        let mut start = before
            .bytes()
            .zip(after.bytes())
            .take_while(|(a, b)| a == b)
            .count();
        while !before.is_char_boundary(start) {
            start -= 1;
        }
        let room = before.len().min(after.len()) - start;
        let mut tail = before
            .bytes()
            .rev()
            .zip(after.bytes().rev())
            .take(room)
            .take_while(|(a, b)| a == b)
            .count();
        while !before.is_char_boundary(before.len() - tail)
            || !after.is_char_boundary(after.len() - tail)
        {
            tail -= 1;
        }
        Some(Self {
            range: start..before.len() - tail,
            text: after[start..after.len() - tail].to_owned(),
        })
    }

    /// Make the replacement in `markdown`. `false`, with `markdown` untouched,
    /// where `range` is not a range of character boundaries in it.
    pub fn apply(&self, markdown: &mut String) -> bool {
        let Range { start, end } = self.range;
        let fits = start <= end
            && end <= markdown.len()
            && markdown.is_char_boundary(start)
            && markdown.is_char_boundary(end);
        if fits {
            markdown.replace_range(start..end, &self.text);
        }
        fits
    }
}

/// An [`Edit`], and the text its range held at the revision it was made for.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Replace {
    pub edit: Edit,
    pub was: String,
}

/// A change to an open article's markdown, made by another writer than the
/// window holding it open: an agent, or a write on disk.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Change {
    /// Replacements in the markdown at `revision`, in order, each in the text
    /// the one before it left.
    Edits {
        revision: u64,
        replaces: Vec<Replace>,
    },
    /// The markdown, whole.
    Whole(String),
}

impl Change {
    /// The edits that make this change in `markdown`, which is at revision
    /// `current`, in order, each in the text the one before it left. At an
    /// older revision each replacement is made where the text it replaces
    /// occurs exactly once, and the change is refused where one does not.
    pub fn edits(&self, current: u64, markdown: &str) -> Result<Vec<Edit>, String> {
        let (revision, replaces) = match self {
            Self::Whole(text) => return Ok(Vec::from_iter(Edit::between(markdown, text))),
            Self::Edits { revision, replaces } => (*revision, replaces),
        };
        if revision == current {
            return Ok(replaces
                .iter()
                .map(|replace| replace.edit.clone())
                .collect());
        }
        let mut text = markdown.to_owned();
        let mut edits = Vec::with_capacity(replaces.len());
        for replace in replaces {
            let found: Vec<usize> = match replace.was.is_empty() {
                true => Vec::new(),
                false => text
                    .match_indices(replace.was.as_str())
                    .map(|(at, _)| at)
                    .collect(),
            };
            let [at] = found[..] else {
                return Err(match found.len() {
                    0 => "the text it replaces is no longer in the article".to_owned(),
                    n => format!("the text it replaces now occurs {n} times in the article"),
                });
            };
            let edit = Edit {
                range: at..at + replace.was.len(),
                text: replace.edit.text.clone(),
            };
            edit.apply(&mut text);
            edits.push(edit);
        }
        Ok(edits)
    }
}

/// What a cover is made of.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Cover {
    /// The picture at this path on the machine, imported.
    Picture(PathBuf),
    /// A drawing, written as `cover-<stem>.svg`.
    Drawn { stem: u64, svg: String },
}

/// What an `articles` call, or a read of a project's articles off disk,
/// changed. Carried for the projects the runtime holds open.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Event {
    /// The project's articles, whole and in order: on opening it, and when a
    /// read off disk found one made or gone.
    Listed(Shelf),
    /// An article made, listed first, or changed by a call.
    Changed {
        project: PathBuf,
        article: Held,
    },
    /// An article as another writer left it on disk.
    Read {
        project: PathBuf,
        article: Held,
    },
    Removed {
        project: PathBuf,
        article: String,
    },
    /// A change another writer made to the markdown of an article a window
    /// holds open, for the window to make in its document; `markdown` is what
    /// disk holds after it.
    Edited {
        project: PathBuf,
        article: String,
        change: Change,
        markdown: String,
    },
    /// Another writer's change to the markdown of an article a window holds
    /// open that does not apply over the window's edits not yet written: the
    /// markdown on disk.
    Diverged {
        project: PathBuf,
        article: String,
        markdown: String,
    },
    /// The comments of an article a window holds open, held against the
    /// markdown the runtime holds for it, after a change another writer made.
    Commented {
        project: PathBuf,
        article: String,
        comments: Comments,
    },
    /// The answer to the `fetch` call carrying `ticket`.
    Fetched {
        project: PathBuf,
        article: String,
        ticket: u64,
        markdown: Result<String, String>,
    },
    /// The answer to a `move_to` call: the id the article has in the project
    /// at `to`, or why it did not move. Where it moved, it has left
    /// `project`'s articles with no `Removed`, and `Changed` in `to` comes
    /// before it.
    Moved {
        project: PathBuf,
        article: String,
        to: PathBuf,
        landed: Result<String, String>,
    },
    /// The answer to a `set_cover` call: where the cover of article
    /// `article`, as the project at `project` holds it now, is, or why it
    /// was not set.
    Covered {
        project: PathBuf,
        article: String,
        cover: Result<Option<PathBuf>, String>,
    },
}

impl Event {
    /// The project it is about.
    pub fn project(&self) -> &PathBuf {
        match self {
            Self::Listed(shelf) => &shelf.project,
            Self::Changed { project, .. }
            | Self::Read { project, .. }
            | Self::Removed { project, .. }
            | Self::Edited { project, .. }
            | Self::Diverged { project, .. }
            | Self::Commented { project, .. }
            | Self::Fetched { project, .. }
            | Self::Moved { project, .. }
            | Self::Covered { project, .. } => project,
        }
    }
}

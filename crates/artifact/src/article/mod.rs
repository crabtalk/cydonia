//! A project's articles: where they sit, and what is beside the document.
//!
//! An article is a directory — `articles/<id>/` holding `content.md`, the
//! [`properties`] beside it, and the cover. The markdown is content and
//! nothing else: an article is written to be read by the agent running in that
//! directory, and a path is how it gets handed over.
//!
//! The directory is named for when it was made, and nothing reads that name.
//! An id rather than a title: the title is a property, and a directory named
//! after it would be a second copy of it that a refused rename could leave
//! disagreeing — and a path already handed to an agent is not one we can
//! rewrite the way a vault rewrites its own links.
//!
//! The document a reader opens is the whole of an article that is here. What
//! it is opened *in* is the app's, and stays there.

#[cfg(feature = "store")]
pub mod anchor;
pub mod comments;
#[cfg(feature = "store")]
pub mod cover;
pub mod properties;

#[cfg(feature = "store")]
use crate::{
    document::{carry, carry_assets, repoint},
    entry,
    kind::Kind,
    project::{Project as _, fs},
};
#[cfg(feature = "store")]
use serde::{Deserialize, Serialize};
#[cfg(feature = "store")]
use std::path::{Path, PathBuf};
#[cfg(feature = "store")]
use url::Url;

/// Where a project's articles live, and what the document is called inside the
/// directory that is one.
#[cfg(feature = "store")]
pub(crate) const DIR: &str = "articles";

/// An article as a reader gets one: what it is called, whether it is put away,
/// when it last changed, and where its picture is.
///
/// Not the document. The markdown is read when something opens it — the
/// sidebar lists every article in a project and opens none of them, so a body
/// on this struct would be every article's body loaded to draw a list.
///
/// The cover is a [`Url`] rather than a path because where it is, is the
/// backend's business: a file on this disk says `file://`, and one served over
/// a connection says so in the same field without the shape changing.
#[cfg(feature = "store")]
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Article {
    /// What names this article. The directory it is in, for the filesystem
    /// backend — the document moves within it and the name does not.
    pub id: String,
    pub title: String,
    #[serde(default)]
    pub archived: bool,
    /// When it last changed, as the same millisecond stamp ids carry — what
    /// the sidebar orders on.
    pub touched: u128,
    /// When it was made, where the backend holding it knows.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub created: Option<u128>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cover: Option<Url>,
    /// Its labels — see [`crate::label`].
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub labels: Vec<String>,
}

#[cfg(feature = "store")]
pub use crate::document::{assets, content, touched};

/// Where this project's articles are, whether or not any have been written.
#[cfg(feature = "store")]
pub fn dir(project: &Path) -> PathBuf {
    fs::Project::new(project).cydonia().join(DIR)
}

/// The same, made along with the `.cydonia/` it sits in.
#[cfg(feature = "store")]
pub fn init(project: &Path) -> std::io::Result<PathBuf> {
    Ok(fs::Project::new(project).init()?.join(DIR))
}

/// What names the article a document sits in: the directory it is in, which
/// is what a reader asks for it by.
#[cfg(feature = "store")]
pub fn id_of(content: &Path) -> String {
    content
        .parent()
        .and_then(Path::file_name)
        .and_then(|name| name.to_str())
        .map_or_else(crate::id::mint, str::to_owned)
}

/// An entry's id as a file written by hand or by an older cydonia names it.
/// Files written before article ids named an article by the path of its
/// `content.md`; that reads as the article's id.
#[cfg(feature = "store")]
pub fn stored_id(kind: crate::kind::Kind, written: String) -> String {
    match kind == crate::kind::Kind::Article && written.contains(['/', '\\']) {
        true => id_of(Path::new(&written)),
        false => written,
    }
}

/// This millisecond's directory, or the first after it that is not taken. Two
/// articles made inside one millisecond is the only way that happens.
#[cfg(feature = "store")]
pub fn free(dir: &Path, stamp: u128) -> PathBuf {
    dir.join(crate::stamp::free(stamp, |id| dir.join(id).exists()))
}

// ── moving one to another project ────────────────────────────────

/// Carry an article to another project, document, cover, properties and all.
///
/// Takes the path of the `content.md`, and answers the path it has afterwards.
/// The article keeps its id where the destination has that name free, and takes
/// the next free one where it does not.
///
/// The article's own `assets/` travels with the directory, and the whole paths
/// the body holds into it are rewritten — see [`repoint`]. A body written
/// before those existed points into the source project's shared `assets/`, and
/// those pictures are copied and the document rewritten — see [`carry_assets`].
///
/// The `#number` does not come along: the source tombstones its own, and the
/// destination issues one on the next read. The same for each of its
/// sessions, which move into the destination's `sessions/` — see
/// [`crate::session::record::Record::article`].
#[cfg(feature = "store")]
pub fn move_to(content: &Path, to: &Path) -> std::io::Result<PathBuf> {
    let missing =
        |what: &str| std::io::Error::new(std::io::ErrorKind::InvalidInput, what.to_owned());
    let from_dir = content.parent().ok_or_else(|| missing("no article here"))?;
    let from = project_of(content).ok_or_else(|| missing("no project here"))?;
    if from == to {
        return Ok(content.to_owned());
    }
    let id = id_of(content);
    let dir = init(to)?;
    let landing = match dir.join(&id) {
        taken if taken.exists() => free(&dir, crate::stamp::now()),
        free => free,
    };
    carry(from_dir, &landing)?;
    let arrived = self::content(&landing);
    repoint(&arrived, from_dir, &landing);
    carry_assets(&arrived, from, to);
    carry_sessions(&id, from, &id_of(&arrived), to)?;
    let _ = entry::Registry::open(from).and_then(|registry| registry.remove(Kind::Article, &id));
    Ok(arrived)
}

/// Move the sessions of article `id` in `from` to `to`, as sessions of the
/// article `landed` there. Each keeps its id where `to` has it free.
#[cfg(feature = "store")]
fn carry_sessions(id: &str, from: &Path, landed: &str, to: &Path) -> std::io::Result<()> {
    let (source, target) = (fs::Project::new(from), fs::Project::new(to));
    let failed = |e: crate::error::Error| std::io::Error::other(e.to_string());
    for summary in source.sessions() {
        if summary.article.as_deref() != Some(id) {
            continue;
        }
        let old = summary.id;
        let Some(mut record) = source.session(&old) else {
            continue;
        };
        let fresh = target.create_session().map_err(failed)?;
        if target.session(&old).is_some() {
            record.id = fresh;
        }
        record.article = Some(landed.to_owned());
        target.save_session(&record).map_err(failed)?;
        let _ = source.remove_session(&old);
    }
    Ok(())
}

/// Take an article off the disk: the directory is the article, cover and
/// properties included, and its sessions go with it.
///
/// The number it was issued goes with it — a reference that outlived the thing
/// it named would be read back as an article nobody can open. Best effort on
/// the registry alone: the files are gone either way, and a number left behind
/// is retired by the next read.
#[cfg(feature = "store")]
pub fn remove(content: &Path) -> std::io::Result<()> {
    let dir = content
        .parent()
        .ok_or_else(|| std::io::Error::new(std::io::ErrorKind::InvalidInput, "no article here"))?;
    let id = id_of(content);
    let project = project_of(content).map(Path::to_path_buf);
    std::fs::remove_dir_all(dir)?;
    if let Some(project) = &project {
        let store = fs::Project::new(project);
        for record in store.sessions() {
            if record.article.as_deref() == Some(id.as_str()) {
                let _ = store.remove_session(&record.id);
            }
        }
    }
    if let Some(project) = project {
        let _ = entry::Registry::open(&project)
            .and_then(|registry| registry.remove(Kind::Article, &id));
    }
    Ok(())
}

/// The project a `content.md` is in: `<project>/.cydonia/articles/<id>/content.md`.
#[cfg(feature = "store")]
pub fn project_of(content: &Path) -> Option<&Path> {
    content.ancestors().nth(4)
}

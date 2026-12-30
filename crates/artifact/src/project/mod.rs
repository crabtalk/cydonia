//! A project, as whatever holds it: the boards, sessions and articles in one,
//! the numbers they are referred to by, and the reads and writes over them.
//!
//! [`Project`] is what a backend answers, and `fs` is the one cydonia ships
//! — files under the project's own `.cydonia/`. The shapes themselves name no
//! file and open none, which is what lets a board be the same board whichever
//! backend handed it over.
//!
//! Everything is named by id. A path is a detail of `fs` and never crosses
//! this trait.

use crate::{
    article::{Article, comments::Comments, properties::Properties},
    board::Board,
    canvas::{Canvas, Document as CanvasDocument},
    design::{Artboard, Design},
    film::Film,
    kind::Kind,
    session::{chat::AppData, number::Number, record::Record, summary::Summary},
};
pub use root::Root;
use sha2::{Digest as _, Sha256};
use std::path::PathBuf;

pub mod fs;
pub mod layout;
mod root;

/// What a [`Project`] answers a write or a lookup with.
pub type Result<T> = std::result::Result<T, crate::error::Error>;

/// A watch a backend keeps up for as long as this is held.
pub struct Watching {
    /// Whether it is on everything the backend reads back. `false` for one on
    /// a stand-in that only knocks when the real thing can be watched, which
    /// is when the caller asks again.
    pub settled: bool,
    _guard: Box<dyn Send>,
}

impl Watching {
    pub fn new(settled: bool, guard: impl Send + 'static) -> Self {
        Self {
            settled,
            _guard: Box::new(guard),
        }
    }
}

pub trait Project {
    // ── boards ───────────────────────────────────────────────────────

    /// This project's boards, most recently written first.
    fn boards(&self) -> Vec<Board>;

    /// One board, without reading the rest of the project.
    fn board(&self, id: &str) -> Option<Board>;

    /// Mint a board and file it, called and keyed as the caller has them.
    /// An empty key is derived from the name, clear of the keys the project's
    /// other boards hold — see [`crate::board::key`].
    fn create_board(&self, name: &str, key: &str, view: crate::board::View) -> Result<Board>;

    /// Write a board back, and take the time it was written at — the key the
    /// sidebar orders on, which only the backend knows — and the version it
    /// now has. Refused with [`crate::error::Error::Stale`] when the board carries a version the
    /// backend no longer holds, or when it is gone.
    fn save_board(&self, board: &mut Board) -> Result<()>;

    /// Take a board out, and retire its number.
    fn remove_board(&self, id: &str) -> Result<()>;

    // ── sessions ─────────────────────────────────────────────────────

    /// Every session filed here, most recently updated first, without their
    /// transcripts.
    fn sessions(&self) -> Vec<Summary>;

    /// One session, without reading the rest of the project.
    fn session(&self, id: &str) -> Option<Record>;

    /// Mint the id a session is filed under from here on. Called on its first
    /// write and not before: opening a project must not put anything in it.
    fn create_session(&self) -> Result<String>;

    /// Write the record, and its [`Record::draft`] beside it.
    fn save_session(&self, record: &Record) -> Result<()>;

    /// [`Self::save_session`] of `record` holding only its items from `from`
    /// on, those before being as last saved.
    fn extend_session(&self, record: &Record, from: usize) -> Result<()>;

    /// Write the draft of session `id` alone, empty when there is none. Its
    /// record must already be written.
    fn save_draft(&self, id: &str, draft: &str) -> Result<()>;

    /// What the app's call `call` of session `session` was made with and
    /// answered.
    fn app_data(&self, session: &str, call: &str) -> Result<AppData>;

    /// Keep `data` as call `call`'s, until the session is taken out.
    fn save_app_data(&self, session: &str, call: &str, data: &AppData) -> Result<()>;

    /// Take a session out, and retire its number.
    fn remove_session(&self, id: &str) -> Result<()>;

    fn canvases(&self) -> Vec<Canvas>;
    fn canvas(&self, id: &str) -> Option<Canvas>;
    fn create_canvas(&self, title: &str, document: &CanvasDocument) -> Result<Canvas>;
    fn save_canvas(&self, canvas: &mut Canvas) -> Result<()>;
    fn remove_canvas(&self, id: &str) -> Result<()>;

    /// Lists design metadata without reading artboard files.
    fn designs(&self) -> Vec<Design>;
    fn design(&self, id: &str) -> Option<Design>;
    fn create_design(&self, title: &str) -> Result<Design>;
    fn design_artboard_revision(&self, design: &str, artboard: &str) -> Option<String>;

    fn load_design_revisions(&self, design: &mut Design) {
        for artboard in &mut design.artboards {
            artboard.revision = self.design_artboard_revision(&design.id, &artboard.id);
        }
        design.revisions_loaded = true;
    }

    fn save_design(&self, design: &mut Design) -> Result<()>;
    fn remove_design(&self, id: &str) -> Result<()>;
    /// Add an empty artboard to the end of `design` and save it.
    fn add_design_artboard(&self, design: &mut Design, title: &str) -> Result<Artboard>;
    /// Take artboard `artboard` out of `design`, files and all, and save it.
    fn remove_design_artboard(&self, design: &mut Design, artboard: &str) -> Result<()>;

    /// Lists film metadata without reading shots' files.
    fn films(&self) -> Vec<Film>;
    fn film(&self, id: &str) -> Option<Film>;
    fn create_film(&self, title: &str) -> Result<Film>;
    /// What the files of the shot page at `dir`, from the film's directory,
    /// are now; `None` with no `index.html`.
    fn film_page_revision(&self, film: &str, dir: &std::path::Path) -> Option<String>;
    /// What the sound files of film `film` are, as one version; `None` with
    /// none.
    fn film_sounds_revision(&self, film: &str) -> Option<String>;

    /// The files brought into `film`, by name, and the shots each is in.
    fn film_files(&self, film: &Film) -> Vec<crate::film::media::File>;

    fn load_film_revisions(&self, film: &mut Film) {
        for shot in &mut film.shots {
            shot.take.revision = self.film_page_revision(&film.id, &shot.dir());
            let next = shot.next.as_ref().map(|next| shot.dir_of(next));
            if let (Some(next), Some(dir)) = (&mut shot.next, next) {
                next.revision = self.film_page_revision(&film.id, &dir);
            }
        }
        film.sounds_revision = self.film_sounds_revision(&film.id);
        film.files = self.film_files(film);
        film.revisions_loaded = true;
    }

    fn save_film(&self, film: &mut Film) -> Result<()>;
    fn remove_film(&self, id: &str) -> Result<()>;

    // ── articles ─────────────────────────────────────────────────────

    /// Every article filed here, most recently touched first. Bodies are not
    /// read.
    fn articles(&self) -> Vec<Article>;

    /// One article, without reading the rest of the project.
    fn article(&self, id: &str) -> Option<Article>;

    /// Mint an article holding this markdown, with no properties.
    fn create_article(&self, markdown: &str) -> Result<Article>;

    /// An article's markdown.
    fn read_article(&self, id: &str) -> Result<String>;

    /// Write an article's markdown, carrying its comments through the change.
    fn write_article(&self, id: &str, markdown: &str) -> Result<()>;

    /// An article's comments as written, held against the markdown their hash
    /// names — see [`Comments::carry`].
    fn comments(&self, id: &str) -> Comments;

    /// Write an article's comments, their ranges into its markdown as it
    /// stands. No comments takes the file out.
    fn save_comments(&self, id: &str, comments: &Comments) -> Result<()>;

    /// What an article holds beside its markdown. Default for one that has
    /// none.
    fn properties(&self, id: &str) -> Properties;

    /// Write the properties back. Keys this crate does not know about are
    /// kept.
    fn save_properties(&self, id: &str, properties: &Properties) -> Result<()>;

    /// Take an article out, its assets and cover with it, and retire its
    /// number.
    fn remove_article(&self, id: &str) -> Result<()>;

    /// One of the pictures in an article's body, by the name it was filed
    /// under.
    fn asset(&self, id: &str, name: &str) -> Result<Vec<u8>>;

    fn put_asset(&self, id: &str, name: &str, bytes: &[u8]) -> Result<()>;

    // ── changes ──────────────────────────────────────────────────────

    /// Changed paths are relative to the project store. An empty path requests
    /// a full re-read. The callback may run on any thread.
    fn watch(&self, knock: impl Fn(Vec<PathBuf>) + Send + Sync + 'static) -> Option<Watching> {
        let _ = knock;
        None
    }

    // ── numbers ──────────────────────────────────────────────────────

    /// The project-wide number an entry is referred to by (`#12`), issued on
    /// first ask. Every client of one project must get the same answer.
    fn number(&self, kind: Kind, id: &str) -> Result<u64>;

    /// The id a number was issued to, or `None` for one never issued or
    /// retired.
    fn resolve(&self, kind: Kind, number: u64) -> Result<Option<String>>;

    /// Retire an entry's number. It is never issued again.
    fn retire(&self, kind: Kind, id: &str) -> Result<()>;

    /// What session `id` is called by — see [`crate::entry::Registry::session`].
    fn session_number(&self, id: &str, agent: bool) -> Result<Option<Number>>;

    /// Issue session `id` a number among the agent `handle`'s.
    fn number_agent_session(&self, handle: &str, id: &str) -> Result<Number>;

    /// Move session `id` among the agent `handle`'s — see
    /// [`crate::entry::Registry::move_agent_session`].
    fn move_agent_session(&self, handle: &str, id: &str) -> Result<Option<Number>>;

    /// The numbers session `id` had under other handles, which still name it.
    fn former_sessions(&self, id: &str) -> Result<Vec<Number>>;

    /// The session a number names, or `None` for one never issued or retired.
    fn resolve_session(&self, number: &Number) -> Result<Option<String>>;
}

/// What a file held, as the version a save is checked against: a hash of the
/// bytes, so every build of cydonia reading one file agrees on it. It is also
/// the content hash a file is fetched from another machine by.
pub fn version(bytes: &[u8]) -> String {
    hex(Sha256::digest(bytes).as_slice())
}

/// [`version`] of what `reader` reads to its end.
pub fn version_of(mut reader: impl std::io::Read) -> std::io::Result<String> {
    let mut hasher = Sha256::new();
    std::io::copy(&mut reader, &mut hasher)?;
    Ok(hex(hasher.finalize().as_slice()))
}

fn hex(digest: &[u8]) -> String {
    digest.iter().map(|byte| format!("{byte:02x}")).collect()
}

//! The articles of the projects the runtime holds, and every write to them:
//! `protocol::articles`, answered by [`Articles`].
//!
//! The runtime holds a copy of the markdown of each article a window holds
//! open, at the revision of the window's document, and writes it on its
//! writer once [`PAUSE`] passes with no edit. `Open::written` is what disk
//! holds as the runtime last wrote or read it: a read off disk holding
//! anything else is another writer's.

use crate::shelves::{Kept, Note, Shelves, disk::Disk};
use artifact::{
    article::{
        self as layout,
        comments::{Author, Comment, Comments},
        properties::{self, CommentDisplay},
    },
    error::Error,
    kind::Kind,
    label,
    project::{Project as _, fs},
    search::{self, Document, Match, Query},
    stamp,
};
use protocol::{
    article::{Change, Cover, Edit, Event, Held, Replace, Shelf},
    articles::Handler,
    project::Relabel,
};
use std::{
    path::{Path, PathBuf},
    sync::{
        Arc, Mutex, PoisonError,
        mpsc::{self, Receiver, Sender},
    },
    time::{Duration, Instant},
};
use tokio::sync::Notify;
use url::Url;

/// How long a copy waits with no edit before it is written.
pub const PAUSE: Duration = Duration::from_millis(500);

/// What articles were called before they were named for their age, and what an
/// unnamed one was called among them.
const UNTITLED: &str = "untitled";

/// Calls the writer carried out, each by its number, and what it came to.
type Answers<T> = Vec<(u64, Result<T, String>)>;

/// The articles of every project the runtime holds, the copies of those a
/// window holds open, and what their calls changed since the last take.
pub struct Articles {
    shelves: Shelves<Held>,
    open: Vec<Open>,
    /// Events beyond the shelves' notes, in the order made.
    events: Vec<Event>,
    /// Told when a copy was last edited.
    pause: Sender<Instant>,
    /// What reads off disk on the writer found for the copies held open.
    found: Arc<Mutex<Vec<Found>>>,
    /// The answers to `fetch` calls read on the writer, not yet taken.
    fetched: Arc<Mutex<Vec<Event>>>,
    /// The moves carried out on the writer, not yet taken.
    moved: Arc<Mutex<Vec<Moved>>>,
    /// The covers set on the writer, not yet taken.
    covered: Arc<Mutex<Vec<Covered>>>,
    /// How many moves and covers were asked for.
    asked: u64,
    /// The articles asked to move and not yet landed.
    moving: Vec<Moving>,
    wake: Arc<Notify>,
}

/// Where an article is on disk: its project's store and its id there. A move
/// changes it on the writer as it lands there; each job on the writer reads it
/// as it runs.
#[derive(Clone)]
struct Place(Arc<Mutex<(fs::Project, String)>>);

impl Place {
    fn new(store: fs::Project, id: &str) -> Self {
        Self(Arc::new(Mutex::new((store, id.to_owned()))))
    }

    /// The store and the id, as they stand now.
    fn get(&self) -> (fs::Project, String) {
        self.0
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }

    fn set(&self, store: fs::Project, id: String) {
        *self.0.lock().unwrap_or_else(PoisonError::into_inner) = (store, id);
    }
}

/// An article asked to move and not yet landed.
struct Moving {
    /// The project as its shelf names it.
    project: PathBuf,
    id: String,
    place: Place,
    /// Whether it was removed since.
    removed: bool,
}

/// A cover set on the writer.
struct Covered {
    /// [`Articles::asked`] when it was asked for.
    number: u64,
    /// The project the article was in when it was set.
    root: PathBuf,
    id: String,
    /// Where the cover is, or why it was not set.
    cover: Result<Option<PathBuf>, String>,
}

/// An article carried to another project on the writer.
struct Moved {
    /// [`Articles::asked`] when it was asked for.
    number: u64,
    /// The project as its shelf names it.
    project: PathBuf,
    id: String,
    /// The project it was carried to, as its shelf names it.
    to: PathBuf,
    /// The article as it landed there, or why it did not move.
    landed: Result<Held, String>,
}

/// What disk held for an article held open, read after the writes asked for
/// before it.
struct Found {
    project: PathBuf,
    id: String,
    /// [`Open::writes`] when the read was asked for.
    writes: u64,
    markdown: Option<String>,
    comments: Comments,
}

/// An article a window holds open.
struct Open {
    /// The project as its shelf names it.
    project: PathBuf,
    /// The project as the filesystem resolves it.
    settled: PathBuf,
    id: String,
    /// The projects, as named and as resolved, and the ids it was held under
    /// before it moved. A call naming it by one of them reaches it.
    was: Vec<(PathBuf, PathBuf, String)>,
    place: Place,
    markdown: String,
    revision: u64,
    written: String,
    /// When the copy last moved away from what is written; `None` while there
    /// is nothing to write.
    edited: Option<Instant>,
    /// The comments as the window last had them, held against `markdown`.
    comments: Comments,
    /// The newest comment id the window has been given.
    known: u64,
    /// How many writes of it were asked for.
    writes: u64,
    /// Whether what disk holds for it has been read since it was opened.
    loaded: bool,
    /// The markdown a fetch answered that the window's document was made of,
    /// until what disk holds is read.
    fetched: Option<String>,
    /// The comments the window saved before what disk holds was read, in the
    /// order saved. The window had been given none.
    waiting: Vec<Comments>,
}

/// What an agent's change to an article's markdown came to.
pub(crate) enum Written {
    /// Made in the runtime's copy, and written.
    Made,
    /// The article is held open: the change is the window's to make.
    Held(Change),
}

impl Kept for Held {
    fn id(&self) -> &str {
        &self.id
    }

    fn rebase(&mut self, _: &Self) {}

    fn touched(&self) -> u128 {
        self.touched
    }

    fn touch(&mut self, at: u128) {
        self.touched = at;
    }

    fn labels(&self) -> &[String] {
        &self.properties.labels
    }

    fn labels_mut(&mut self) -> &mut Vec<String> {
        &mut self.properties.labels
    }

    fn seal(&mut self) {
        self.properties.labels = label::normalize_all(&self.properties.labels);
    }

    fn holds_the_same(&self, other: &Self) -> bool {
        self.number == other.number
            && self.properties == other.properties
            && self.created == other.created
            && self.cover == other.cover
    }

    fn read(store: &fs::Project, id: &str) -> Option<Self> {
        Some(held(store, store.article(id)?))
    }

    fn read_all(store: &fs::Project) -> Vec<Self> {
        migrate(store.root());
        store
            .articles()
            .into_iter()
            .map(|article| held(store, article))
            .collect()
    }

    fn save(store: &fs::Project, record: &mut Self) -> Result<(), Error> {
        store.save_properties(&record.id, &record.properties)
    }

    fn remove(store: &fs::Project, id: &str) -> Result<(), Error> {
        store.remove_article(id)
    }
}

/// Article `article` of `store`, as the runtime holds it.
fn held(store: &fs::Project, article: layout::Article) -> Held {
    Held {
        number: store.number(Kind::Article, &article.id).ok(),
        properties: store.properties(&article.id),
        touched: article.touched,
        created: article.created,
        cover: article.cover,
        id: article.id,
    }
}

impl Articles {
    pub(crate) fn new(disk: Disk<Held>, wake: Arc<Notify>) -> Self {
        let (pause, edits) = mpsc::channel();
        std::thread::Builder::new()
            .name("cydonia-pause".to_owned())
            .spawn({
                let wake = wake.clone();
                move || wait_out(&edits, &wake)
            })
            .unwrap_or_else(|error| panic!("failed to start cydonia-pause: {error}"));
        Self {
            shelves: Shelves::new(disk),
            open: Vec::new(),
            events: Vec::new(),
            pause,
            found: Arc::default(),
            fetched: Arc::default(),
            moved: Arc::default(),
            covered: Arc::default(),
            asked: 0,
            moving: Vec::new(),
            wake,
        }
    }

    pub(crate) fn open_project(&mut self, path: &Path, store: fs::Project) {
        self.shelves.open(path, store);
    }

    /// Let the articles of the project opened at `path` go, the copies held
    /// open there written first.
    pub(crate) fn close_project(&mut self, path: &Path) {
        let ids: Vec<String> = self
            .open
            .iter()
            .filter(|open| open.project == path || open.settled == path)
            .map(|open| open.id.clone())
            .collect();
        for id in ids {
            Handler::close(self, path.to_path_buf(), id);
        }
        self.shelves.close(path);
    }

    /// Let the articles of every project not open go, to be read again off
    /// disk when next named.
    pub fn forget_closed(&mut self) {
        self.shelves.forget_closed();
    }

    /// Whether events wait for a take.
    pub fn changed(&self) -> bool {
        self.shelves.changed() || !self.events.is_empty()
    }

    pub(crate) fn land(&mut self) {
        self.shelves.land();
        let found = std::mem::take(&mut *self.found.lock().unwrap_or_else(PoisonError::into_inner));
        for found in found {
            self.take_found(found);
        }
        let fetched =
            std::mem::take(&mut *self.fetched.lock().unwrap_or_else(PoisonError::into_inner));
        self.events.extend(fetched);
        self.take_written();
    }

    /// Take the moves, then the covers, the writer carried out; answers each
    /// by its number.
    fn take_written(&mut self) -> (Answers<Held>, Answers<Option<PathBuf>>) {
        let moved = std::mem::take(&mut *self.moved.lock().unwrap_or_else(PoisonError::into_inner));
        let moved = moved
            .into_iter()
            .map(|moved| (moved.number, self.take_moved(moved)))
            .collect();
        let covered =
            std::mem::take(&mut *self.covered.lock().unwrap_or_else(PoisonError::into_inner));
        let covered = covered
            .into_iter()
            .map(|covered| (covered.number, self.take_covered(covered)))
            .collect();
        (moved, covered)
    }

    /// Carry article `article` of the project at `project` to the project at
    /// `to`, waiting for the writer; answers it as it landed there. Its events
    /// are those of [`Handler::move_to`].
    pub fn move_now(
        &mut self,
        project: PathBuf,
        article: String,
        to: PathBuf,
    ) -> Result<Held, String> {
        let number = self.start_move(&project, &article, &to)?;
        self.shelves.settle();
        self.shelves.land();
        let (moved, _) = self.take_written();
        moved
            .into_iter()
            .find_map(|(asked, landed)| (asked == number).then_some(landed))
            .unwrap_or_else(|| Err("the article did not land".to_owned()))
    }

    /// Put `cover` over article `article` of the project at `project`,
    /// waiting for the writer; answers where the cover is. Its events are
    /// those of [`Handler::set_cover`].
    pub fn cover_now(
        &mut self,
        project: PathBuf,
        article: String,
        cover: Option<Cover>,
    ) -> Result<Option<PathBuf>, String> {
        let number = self.start_cover(&project, &article, cover)?;
        self.shelves.settle();
        self.shelves.land();
        let (_, covered) = self.take_written();
        covered
            .into_iter()
            .find_map(|(asked, cover)| (asked == number).then_some(cover))
            .unwrap_or_else(|| Err("the cover was not set".to_owned()))
    }

    /// Ask the writer to put `cover` over article `id` of the project at
    /// `project`, after the writes asked for before; answers the call's
    /// number.
    fn start_cover(
        &mut self,
        project: &Path,
        id: &str,
        cover: Option<Cover>,
    ) -> Result<u64, String> {
        self.get(project, id)?;
        let place = self.place(project, id)?;
        self.asked += 1;
        let number = self.asked;
        let (covered, wake) = (self.covered.clone(), self.wake.clone());
        self.shelves.after(move || {
            let (store, id) = place.get();
            let cover = put_cover(&store, &id, cover);
            covered
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .push(Covered {
                    number,
                    root: store.root().to_path_buf(),
                    id,
                    cover,
                });
            wake.notify_one();
        });
        Ok(number)
    }

    /// Take a cover the writer set: the article, where its project still
    /// holds it, wears it.
    fn take_covered(&mut self, covered: Covered) -> Result<Option<PathBuf>, String> {
        let Covered {
            root, id, cover, ..
        } = covered;
        if let Ok(to) = &cover {
            let url = to.as_deref().and_then(|to| Url::from_file_path(to).ok());
            let now = stamp::now();
            self.shelves.refresh(&root, &id, |held| {
                held.cover = url;
                held.touched = now;
            });
        }
        let project = self
            .shelves
            .held(&root)
            .map_or_else(|| root.clone(), |(named, _)| named.to_path_buf());
        self.events.push(Event::Covered {
            project,
            article: id,
            cover: cover.clone(),
        });
        cover
    }

    /// Ask the writer to carry article `id` of the project at `project` to
    /// the project at `to`, after the writes asked for before; answers the
    /// move's number.
    fn start_move(&mut self, project: &Path, id: &str, to: &Path) -> Result<u64, String> {
        self.get(project, id)?;
        if self.moving(project, id) {
            return Err(format!("article {id} is already moving"));
        }
        let there = self.shelves.store(to)?;
        let place = self.place(project, id)?;
        let named = |shelves: &Shelves<Held>, path: &Path| {
            shelves
                .held(path)
                .map_or_else(|| path.to_path_buf(), |(named, _)| named.to_path_buf())
        };
        let (project, to) = (named(&self.shelves, project), named(&self.shelves, to));
        self.write_copy(&project, id);
        self.moving.push(Moving {
            project: project.clone(),
            id: id.to_owned(),
            place: place.clone(),
            removed: false,
        });
        self.asked += 1;
        let number = self.asked;
        let (moved, wake, id) = (self.moved.clone(), self.wake.clone(), id.to_owned());
        self.shelves.after(move || {
            let (store, at) = place.get();
            let landed = store
                .article_file(&at)
                .map_err(|error| error.to_string())
                .and_then(|content| {
                    layout::move_to(&content, &to).map_err(|error| error.to_string())
                })
                .and_then(|arrived| {
                    let landed = there
                        .article(&layout::id_of(&arrived))
                        .ok_or_else(|| "the article did not land".to_owned())?;
                    Ok(held(&there, landed))
                });
            if let Ok(held) = &landed {
                place.set(there, held.id.clone());
            }
            moved
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .push(Moved {
                    number,
                    project,
                    id,
                    to,
                    landed,
                });
            wake.notify_one();
        });
        Ok(number)
    }

    /// Take a move the writer carried out: the article let go where it was
    /// and held where it landed, with the properties given it meanwhile, and
    /// its copy held open there under the id it has there. Answers it as it
    /// landed.
    fn take_moved(&mut self, moved: Moved) -> Result<Held, String> {
        let Moved {
            project,
            id,
            to,
            landed,
            ..
        } = moved;
        let at = self
            .moving
            .iter()
            .position(|moving| moving.project == project && moving.id == id);
        let landed = match at.is_some_and(|at| self.moving.remove(at).removed) {
            true => Err("the article was removed".to_owned()),
            false => landed,
        };
        if let Ok(landed) = &landed {
            let given = self
                .shelves
                .get(&project, &id)
                .map(|held| held.properties.clone());
            self.shelves.forget(&project, &id, false);
            if self.shelves.get(&to, &landed.id).is_none() {
                let _ = self.shelves.add(&to, landed.clone());
            }
            if let Some(given) = given {
                self.shelves.write(&to, &landed.id, true, move |held| {
                    held.properties = given.clone();
                    true
                });
            }
            let settled = to.canonicalize().unwrap_or_else(|_| to.clone());
            for open in self
                .open
                .iter_mut()
                .filter(|open| open.project == project && open.id == id)
            {
                let was = std::mem::replace(&mut open.id, landed.id.clone());
                let named = std::mem::replace(&mut open.project, to.clone());
                let resolved = std::mem::replace(&mut open.settled, settled.clone());
                open.was.push((named, resolved, was));
            }
        }
        self.events.push(Event::Moved {
            project,
            article: id,
            to,
            landed: landed
                .as_ref()
                .map(|held| held.id.clone())
                .map_err(String::clone),
        });
        landed
    }

    pub(crate) fn relabel(&mut self, relabel: &Relabel) {
        self.shelves.relabel(relabel);
    }

    /// The events made since the last take, in the order they were made.
    pub(crate) fn take_events(&mut self) -> Vec<Event> {
        let mut events: Vec<Event> = self
            .shelves
            .take_notes()
            .into_iter()
            .filter_map(|note| match note {
                Note::Listed(project, articles) => Some(Event::Listed(Shelf { project, articles })),
                Note::Changed(project, article) => Some(Event::Changed { project, article }),
                Note::Read(project, article) | Note::Refused(project, article) => {
                    Some(Event::Read { project, article })
                }
                Note::Removed(project, article) => Some(Event::Removed { project, article }),
                Note::Made(..) => None,
            })
            .collect();
        events.append(&mut self.events);
        events
    }

    /// Write every copy whose last edit is [`PAUSE`] old.
    pub fn write_paused(&mut self) {
        let due: Vec<(PathBuf, String)> = self
            .open
            .iter()
            .filter(|open| open.edited.is_some_and(|at| at.elapsed() >= PAUSE))
            .map(|open| (open.project.clone(), open.id.clone()))
            .collect();
        for (project, id) in due {
            self.write_copy(&project, &id);
        }
    }

    /// Write every copy with edits not yet written.
    pub fn write_all(&mut self) {
        let due: Vec<(PathBuf, String)> = self
            .open
            .iter()
            .filter(|open| open.edited.is_some())
            .map(|open| (open.project.clone(), open.id.clone()))
            .collect();
        for (project, id) in due {
            self.write_copy(&project, &id);
        }
    }

    /// The move of article `id` of the project at `project` asked for and
    /// not landed.
    fn moving(&self, project: &Path, id: &str) -> bool {
        let Some((named, _)) = self.shelves.held(project) else {
            return false;
        };
        self.moving
            .iter()
            .any(|moving| moving.project == named && moving.id == id)
    }

    /// Where article `id` of the project at `project` is on disk: the place
    /// its copy held open or its move asked for reads.
    fn place(&mut self, project: &Path, id: &str) -> Result<Place, String> {
        if let Some(ix) = self.open_ix(project, id) {
            return Ok(self.open[ix].place.clone());
        }
        if let Some((named, _)) = self.shelves.held(project)
            && let Some(moving) = self
                .moving
                .iter()
                .find(|moving| moving.project == named && moving.id == id)
        {
            return Ok(moving.place.clone());
        }
        Ok(Place::new(self.shelves.store(project)?, id))
    }

    /// The copy held open of article `id` of the project at `project`: the
    /// one held there under that id, else the one held there under it before
    /// it moved.
    fn open_ix(&self, project: &Path, id: &str) -> Option<usize> {
        let at = |project: &Path| {
            self.open
                .iter()
                .position(|open| {
                    open.id == id && (open.project == project || open.settled == project)
                })
                .or_else(|| {
                    self.open.iter().position(|open| {
                        open.was.iter().any(|(named, settled, was)| {
                            was == id && (named == project || settled == project)
                        })
                    })
                })
        };
        at(project).or_else(|| at(&project.canonicalize().ok()?))
    }

    /// Write the copy of `id` on the writer, after the writes asked for
    /// before, where it is held open and disk holds something else.
    fn write_copy(&mut self, project: &Path, id: &str) {
        let Some(ix) = self.open_ix(project, id) else {
            return;
        };
        let open = &mut self.open[ix];
        open.edited = None;
        if open.markdown == open.written {
            return;
        }
        open.writes += 1;
        open.written = open.markdown.clone();
        let (place, markdown) = (open.place.clone(), open.markdown.clone());
        let (project, id) = (open.project.clone(), open.id.clone());
        self.shelves.after(move || {
            let (store, id) = place.get();
            let _ = store.write_article(&id, &markdown);
        });
        self.touch(&project, &id);
    }

    /// Mark article `id` written now.
    fn touch(&mut self, project: &Path, id: &str) {
        let now = stamp::now();
        self.shelves.refresh(project, id, |held| held.touched = now);
    }

    /// The markdown of article `id`: the copy where it is held open, else
    /// what disk holds once the writes asked for before have landed.
    fn markdown(&mut self, project: &Path, id: &str) -> Result<String, String> {
        if let Some(ix) = self.open_ix(project, id) {
            return Ok(self.open[ix].markdown.clone());
        }
        let place = self.place(project, id)?;
        self.shelves.settle();
        let (store, id) = place.get();
        store.read_article(&id).map_err(|error| error.to_string())
    }

    /// Article `id` of the project at `project`, where the project holds it.
    fn get(&mut self, project: &Path, id: &str) -> Result<Held, String> {
        self.shelves
            .get(project, id)
            .cloned()
            .ok_or_else(|| format!("article {id} is no longer available"))
    }

    /// Write `markdown` as article `id`'s, where no window holds it open.
    fn write_closed(&mut self, project: &Path, id: &str, markdown: String) -> Result<(), String> {
        let place = self.place(project, id)?;
        self.shelves.after(move || {
            let (store, id) = place.get();
            let _ = store.write_article(&id, &markdown);
        });
        self.touch(project, id);
        Ok(())
    }

    /// Replace `old` with `new` in article `id`'s markdown: its one
    /// occurrence, or every one where `all`. Answers how many.
    pub(crate) fn replace(
        &mut self,
        project: &Path,
        id: &str,
        old: &str,
        new: &str,
        all: bool,
    ) -> Result<(usize, Written), String> {
        self.get(project, id)?;
        let markdown = self.markdown(project, id)?;
        let found: Vec<usize> = markdown.match_indices(old).map(|(at, _)| at).collect();
        match found.len() {
            0 => {
                return Err("old_string was not found; read the article and provide exact text, including whitespace".to_owned());
            }
            count if count > 1 && !all => {
                return Err(format!(
                    "old_string matches {count} occurrences; include more surrounding text for a unique match, or set replace_all to true"
                ));
            }
            _ => {}
        }
        let count = found.len();
        let Some(ix) = self.open_ix(project, id) else {
            self.write_closed(project, id, markdown.replacen(old, new, count))?;
            return Ok((count, Written::Made));
        };
        let shift = new.len() as isize - old.len() as isize;
        let replaces = found
            .iter()
            .enumerate()
            .map(|(n, at)| {
                let at = (*at as isize + shift * n as isize) as usize;
                Replace {
                    edit: Edit {
                        range: at..at + old.len(),
                        text: new.to_owned(),
                    },
                    was: old.to_owned(),
                }
            })
            .collect();
        let change = Change::Edits {
            revision: self.open[ix].revision,
            replaces,
        };
        Ok((count, Written::Held(change)))
    }

    /// Give article `id` exactly `markdown`.
    pub(crate) fn rewrite(
        &mut self,
        project: &Path,
        id: &str,
        markdown: String,
    ) -> Result<Written, String> {
        self.get(project, id)?;
        if self.open_ix(project, id).is_some() {
            return Ok(Written::Held(Change::Whole(markdown)));
        }
        self.write_closed(project, id, markdown)?;
        Ok(Written::Made)
    }

    /// Let article `id` go from its window, which no longer answers for it.
    pub(crate) fn release(&mut self, project: &Path, id: &str) {
        Handler::close(self, project.to_path_buf(), id.to_owned());
    }

    /// The comments of article `id`, with `change` made against its markdown
    /// now, and written after the copy. Those of an article a window holds
    /// open are the runtime's own; any other's are read from the file once
    /// the writes asked for before have landed.
    fn change_comments<T>(
        &mut self,
        project: &Path,
        id: &str,
        change: impl FnOnce(&mut Comments, &str) -> Result<T, String>,
    ) -> Result<T, String> {
        let held = self.open_ix(project, id).filter(|ix| self.open[*ix].loaded);
        let Some(ix) = held else {
            self.get(project, id)?;
            let markdown = self.markdown(project, id)?;
            let place = self.place(project, id)?;
            let (store, at) = place.get();
            let mut comments = store.comments(&at);
            comments.carry(None, &markdown);
            let out = change(&mut comments, &markdown)?;
            self.shelves.after(move || {
                let (store, id) = place.get();
                let _ = store.save_comments(&id, &comments);
            });
            return Ok(out);
        };
        let open = &self.open[ix];
        let (mut comments, markdown) = (open.comments.clone(), open.markdown.clone());
        let out = change(&mut comments, &markdown)?;
        comments.stamp(&markdown);
        self.write_copy(project, id);
        let open = &mut self.open[ix];
        open.known = newest(&comments).max(open.known);
        open.comments = comments.clone();
        self.events.push(Event::Commented {
            project: open.project.clone(),
            article: open.id.clone(),
            comments: comments.clone(),
        });
        let place = open.place.clone();
        self.shelves.after(move || {
            let (store, id) = place.get();
            let _ = store.save_comments(&id, &comments);
        });
        Ok(out)
    }

    /// Send every match of `query` in the articles of the project at
    /// `project` a window holds open, as the runtime's copies have them, to
    /// `found`. Answers the ids of those articles.
    pub(crate) fn search(
        &self,
        project: &Path,
        query: &Query,
        found: &Sender<Match>,
    ) -> Vec<String> {
        let Some((named, held)) = self.shelves.held(project) else {
            return Vec::new();
        };
        let held: Vec<&Held> = held.collect();
        let mut searched = Vec::new();
        for open in self.open.iter().filter(|open| open.project == named) {
            let Some(article) = held.iter().find(|article| article.id == open.id) else {
                continue;
            };
            searched.push(open.id.clone());
            let document = Document {
                id: &open.id,
                title: &article.properties.title,
                markdown: &open.markdown,
            };
            if !search::one(&document, query, found) {
                break;
            }
        }
        searched
    }

    /// Read again off disk, once the writes asked for before have landed,
    /// the markdown and comments of the articles of the project at `path` a
    /// window holds open.
    pub(crate) fn reread_open(&mut self, path: &Path) {
        let held: Vec<usize> = (0..self.open.len())
            .filter(|ix| {
                let open = &self.open[*ix];
                open.project == path || open.settled == path
            })
            .collect();
        for ix in held {
            self.read_open(ix);
        }
    }

    /// Read the markdown and comments disk holds for the `ix`th article held
    /// open, on the writer once the writes asked for before have landed.
    fn read_open(&self, ix: usize) {
        let open = &self.open[ix];
        let (found, wake) = (self.found.clone(), self.wake.clone());
        let (place, project, id, writes) = (
            open.place.clone(),
            open.project.clone(),
            open.id.clone(),
            open.writes,
        );
        self.shelves.after(move || {
            let (store, at) = place.get();
            let read = Found {
                markdown: store.read_article(&at).ok(),
                comments: store.comments(&at),
                project,
                id,
                writes,
            };
            found
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .push(read);
            wake.notify_one();
        });
    }

    /// Take what a read off disk found for an article held open: anything but
    /// what the runtime last wrote is another writer's. A read with a write
    /// asked for after it is passed over.
    fn take_found(&mut self, found: Found) {
        let Some(ix) = self.open_ix(&found.project, &found.id) else {
            return;
        };
        let open = &mut self.open[ix];
        if !open.loaded {
            open.loaded = true;
            let fetched = open.fetched.take();
            let same = open.writes == found.writes;
            match (fetched, found.markdown) {
                (Some(fetched), Some(disk)) if disk != fetched => {
                    let unwritten = open.markdown != fetched;
                    self.arrived(ix, &fetched, disk, unwritten);
                }
                (_, Some(disk)) if same => open.written = disk,
                _ => {}
            }
            let open = &mut self.open[ix];
            let mut comments = found.comments;
            comments.carry(Some(&open.written), &open.markdown);
            open.known = newest(&comments);
            open.comments = comments.clone();
            let waiting = std::mem::take(&mut open.waiting);
            self.events.push(Event::Commented {
                project: open.project.clone(),
                article: open.id.clone(),
                comments,
            });
            for saved in waiting {
                let _ = self.change_comments(&found.project, &found.id, |held, _| {
                    keep(held, saved, 0);
                    Ok(())
                });
            }
            return;
        }
        if open.writes != found.writes {
            return;
        }
        if let Some(disk) = found.markdown.filter(|disk| *disk != open.written) {
            let (written, unwritten) = (open.written.clone(), open.edited.is_some());
            self.arrived(ix, &written, disk, unwritten);
        }
        let open = &mut self.open[ix];
        let mut comments = found.comments;
        comments.carry(Some(&open.written), &open.markdown);
        if comments != open.comments {
            open.known = newest(&comments).max(open.known);
            open.comments = comments.clone();
            self.events.push(Event::Commented {
                project: open.project.clone(),
                article: open.id.clone(),
                comments,
            });
        }
    }

    /// Hand the window holding the `ix`th article open another writer's
    /// change from `from` to `disk`: made over the copy's edits not yet
    /// written where `unwritten`, and laid over the copy whole otherwise.
    fn arrived(&mut self, ix: usize, from: &str, disk: String, unwritten: bool) {
        let open = &mut self.open[ix];
        let change = match unwritten {
            false => Some(Change::Edits {
                revision: open.revision,
                replaces: Vec::from_iter(Edit::between(&open.markdown, &disk).map(|edit| {
                    Replace {
                        was: open.markdown[edit.range.clone()].to_owned(),
                        edit,
                    }
                })),
            }),
            true => over(from, &disk, &open.markdown).map(|replace| Change::Edits {
                revision: open.revision,
                replaces: vec![replace],
            }),
        };
        let (project, article) = (open.project.clone(), open.id.clone());
        open.written = disk.clone();
        self.events.push(match change {
            Some(change) => Event::Edited {
                project: project.clone(),
                article: article.clone(),
                change,
                markdown: disk,
            },
            None => {
                open.edited = None;
                Event::Diverged {
                    project: project.clone(),
                    article: article.clone(),
                    markdown: disk,
                }
            }
        });
        self.touch(&project, &article);
    }
}

/// Make `saved`, comments a window saved, what `held` holds: the replies
/// `held` has on them, and the comments in it newer than `known` the window
/// had not been given, are kept.
fn keep(held: &mut Comments, saved: Comments, known: u64) {
    let mut kept = saved;
    kept.take_replies(held);
    let arrived: Vec<Comment> = held
        .comments
        .iter()
        .filter(|comment| {
            comment.id > known && !kept.comments.iter().any(|ours| ours.id == comment.id)
        })
        .cloned()
        .collect();
    kept.comments.extend(arrived);
    kept.content = held.content.clone();
    *held = kept;
}

/// Put `cover` over article `id` of `store` in place of the one it has, or
/// take that off for `None`; answers where the cover is.
fn put_cover(
    store: &fs::Project,
    id: &str,
    cover: Option<Cover>,
) -> Result<Option<PathBuf>, String> {
    let content = store.article_file(id).map_err(|error| error.to_string())?;
    let previous = layout::cover::of(&content);
    let to = match cover {
        None => None,
        Some(Cover::Picture(source)) => {
            let ext = source
                .extension()
                .and_then(|ext| ext.to_str())
                .map(str::to_ascii_lowercase)
                .ok_or_else(|| format!("{} has no extension", source.display()))?;
            let to = layout::cover::path(&content, stamp::now(), &ext);
            if !(layout::cover::is_cover(&source) && source == to) {
                layout::cover::import(&source, &to).map_err(|error| error.to_string())?;
            }
            Some(to)
        }
        Some(Cover::Drawn { stem, svg }) => {
            let to = layout::cover::path(&content, stem, "svg");
            if let Some(dir) = to.parent() {
                std::fs::create_dir_all(dir).map_err(|error| error.to_string())?;
            }
            std::fs::write(&to, svg).map_err(|error| error.to_string())?;
            Some(to)
        }
    };
    if let Some(old) = previous.filter(|old| Some(old) != to.as_ref()) {
        std::fs::remove_file(old).map_err(|error| error.to_string())?;
    }
    Ok(to)
}

/// The newest comment id among `comments`.
fn newest(comments: &Comments) -> u64 {
    comments
        .comments
        .iter()
        .map(|comment| comment.id)
        .max()
        .unwrap_or_default()
}

/// The change from `written` to `disk`, made in `markdown` where the text it
/// replaces occurs there exactly once.
fn over(written: &str, disk: &str, markdown: &str) -> Option<Replace> {
    let edit = Edit::between(written, disk)?;
    let was = &written[edit.range.clone()];
    let found: Vec<usize> = match was.is_empty() {
        true => Vec::new(),
        false => markdown.match_indices(was).map(|(at, _)| at).collect(),
    };
    let [at] = found[..] else {
        return None;
    };
    Some(Replace {
        edit: Edit {
            range: at..at + was.len(),
            text: edit.text,
        },
        was: was.to_owned(),
    })
}

/// On the pause thread: wake the runtime once the latest edit it was told of
/// is [`PAUSE`] old.
fn wait_out(edits: &Receiver<Instant>, wake: &Notify) {
    while let Ok(mut last) = edits.recv() {
        loop {
            let left = PAUSE.saturating_sub(last.elapsed());
            match edits.recv_timeout(left) {
                Ok(at) => last = at,
                Err(mpsc::RecvTimeoutError::Timeout) => break,
                Err(mpsc::RecvTimeoutError::Disconnected) => return,
            }
        }
        wake.notify_one();
    }
}

/// Articles used to sit loose in `.cydonia/` as `foo.md` beside `foo.cover-N.svg`,
/// and the stem was the name the sidebar showed. Give each one a directory of
/// its own age, and keep that stem by writing it in as the title it was.
fn migrate(project: &Path) {
    let Ok(entries) = std::fs::read_dir(layout::dir(project)) else {
        return;
    };
    let loose: Vec<PathBuf> = entries.flatten().map(|entry| entry.path()).collect();
    for path in loose
        .iter()
        .filter(|path| path.extension().is_some_and(|ext| ext == "md"))
    {
        let Some(stem) = path.file_stem().and_then(|stem| stem.to_str()) else {
            continue;
        };
        let to = layout::free(&layout::dir(project), stamp::of(path));
        if std::fs::create_dir_all(&to).is_err() {
            continue;
        }
        let worn = format!("{stem}.");
        for cover in loose.iter().filter_map(|cover| {
            cover
                .file_name()
                .and_then(|name| name.to_str())?
                .strip_prefix(&worn)
                .filter(|tail| tail.starts_with("cover-"))
                .map(|tail| (cover, tail))
        }) {
            let _ = std::fs::rename(cover.0, to.join(cover.1));
        }
        let content = layout::content(&to);
        if std::fs::rename(path, &content).is_ok() && !stem.starts_with(UNTITLED) {
            properties::set_title(&content, stem);
        }
    }
}

impl Handler for Articles {
    fn list(&mut self, project: PathBuf) -> Result<Vec<Held>, String> {
        self.shelves.list(&project)
    }

    fn read(&mut self, project: PathBuf, article: String) -> Result<String, String> {
        self.get(&project, &article)?;
        self.markdown(&project, &article)
    }

    fn fetch(&mut self, project: PathBuf, article: String, ticket: u64) {
        let (fetched, wake) = (self.fetched.clone(), self.wake.clone());
        let answer = move |project, article, markdown| {
            fetched
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .push(Event::Fetched {
                    project,
                    article,
                    ticket,
                    markdown,
                });
            wake.notify_one();
        };
        if let Some(ix) = self.open_ix(&project, &article) {
            let markdown = self.open[ix].markdown.clone();
            return answer(project, article, Ok(markdown));
        }
        let place = self
            .get(&project, &article)
            .and_then(|_| self.place(&project, &article));
        match place {
            Ok(place) => self.shelves.after(move || {
                let (store, at) = place.get();
                let read = store.read_article(&at);
                answer(project, article, read.map_err(|error| error.to_string()))
            }),
            Err(error) => answer(project, article, Err(error)),
        }
    }

    fn create(
        &mut self,
        project: PathBuf,
        title: String,
        markdown: String,
    ) -> Result<Held, String> {
        let store = self.shelves.store(&project)?;
        let made = store
            .create_article(&markdown)
            .map_err(|error| error.to_string())?;
        if !title.is_empty() {
            let named = properties::Properties {
                title,
                ..Default::default()
            };
            store
                .save_properties(&made.id, &named)
                .map_err(|error| error.to_string())?;
        }
        let made = store
            .article(&made.id)
            .ok_or_else(|| "the article was not written".to_owned())?;
        let held = held(&store, made);
        self.shelves.add(&project, held.clone())?;
        Ok(held)
    }

    fn open(
        &mut self,
        project: PathBuf,
        article: String,
        revision: u64,
        markdown: String,
        fetched: Option<String>,
    ) -> bool {
        let ix = match self.open_ix(&project, &article) {
            Some(ix) => {
                let open = &mut self.open[ix];
                open.revision = revision;
                let old = std::mem::replace(&mut open.markdown, markdown);
                open.comments.carry(Some(&old), &open.markdown);
                if open.markdown != open.written {
                    open.edited = Some(Instant::now());
                    let _ = self.pause.send(Instant::now());
                }
                ix
            }
            None => {
                if self.shelves.get(&project, &article).is_none() {
                    return false;
                }
                let Some((named, _)) = self.shelves.held(&project) else {
                    return false;
                };
                let named = named.to_path_buf();
                let Ok(place) = self.place(&project, &article) else {
                    return false;
                };
                self.open.push(Open {
                    settled: named.canonicalize().unwrap_or_else(|_| named.clone()),
                    project: named,
                    writes: 0,
                    loaded: false,
                    fetched,
                    known: 0,
                    id: article,
                    was: Vec::new(),
                    place,
                    written: markdown.clone(),
                    markdown,
                    revision,
                    edited: None,
                    comments: Comments::default(),
                    waiting: Vec::new(),
                });
                self.read_open(self.open.len() - 1);
                self.open.len() - 1
            }
        };
        let open = &self.open[ix];
        if open.loaded {
            self.events.push(Event::Commented {
                project: open.project.clone(),
                article: open.id.clone(),
                comments: open.comments.clone(),
            });
        }
        true
    }

    fn edit(&mut self, project: PathBuf, article: String, revision: u64, edits: Vec<Edit>) -> bool {
        let Some(ix) = self.open_ix(&project, &article) else {
            return false;
        };
        let open = &mut self.open[ix];
        if open.revision != revision {
            return false;
        }
        let mut markdown = open.markdown.clone();
        if !edits.iter().all(|edit| edit.apply(&mut markdown)) {
            return false;
        }
        open.markdown = markdown;
        open.revision += 1;
        open.edited = (open.markdown != open.written).then(Instant::now);
        if let Some(at) = open.edited {
            let _ = self.pause.send(at);
        }
        true
    }

    fn close(&mut self, project: PathBuf, article: String) {
        self.write_copy(&project, &article);
        let Some(ix) = self.open_ix(&project, &article) else {
            return;
        };
        let open = self.open.remove(ix);
        if open.waiting.is_empty() {
            return;
        }
        let (place, markdown, waiting) = (open.place, open.markdown, open.waiting);
        self.shelves.after(move || {
            let (store, id) = place.get();
            let mut held = store.comments(&id);
            held.carry(None, &markdown);
            for saved in waiting {
                keep(&mut held, saved, 0);
            }
            let _ = store.save_comments(&id, &held);
        });
    }

    fn save_comments(&mut self, project: PathBuf, article: String, comments: Comments) -> bool {
        let known = match self.open_ix(&project, &article) {
            Some(ix) if !self.open[ix].loaded => {
                self.open[ix].waiting.push(comments);
                return true;
            }
            Some(ix) => self.open[ix].known,
            None => u64::MAX,
        };
        let saved = self.change_comments(&project, &article, |held, _| {
            keep(held, comments, known);
            Ok(())
        });
        saved.is_ok()
    }

    fn comment(
        &mut self,
        project: PathBuf,
        article: String,
        quote: String,
        note: String,
        turn: Option<String>,
    ) -> Result<u64, String> {
        self.change_comments(&project, &article, |comments, markdown| {
            let found: Vec<usize> = markdown.match_indices(&quote).map(|(at, _)| at).collect();
            let start = match found[..] {
                [at] => at,
                [] => {
                    return Err("quote was not found; read the article and provide exact text, including whitespace".to_owned());
                }
                ref many => {
                    return Err(format!(
                        "quote matches {} occurrences; include more surrounding text for a unique match",
                        many.len()
                    ));
                }
            };
            let id = comments.fresh_id(stamp::now() as u64);
            comments.comments.push(Comment::new(
                id,
                markdown,
                start..start + quote.len(),
                note,
                turn,
            ));
            Ok(id)
        })
    }

    fn reply(
        &mut self,
        project: PathBuf,
        article: String,
        comment: u64,
        answer: String,
        turn: Option<String>,
    ) -> Result<(), String> {
        self.change_comments(&project, &article, |comments, _| {
            let held = comments
                .get_mut(comment)
                .ok_or_else(|| format!("no note {comment}"))?;
            held.reply(Author::Agent, answer, turn);
            Ok(())
        })
    }

    fn rename(&mut self, project: PathBuf, article: String, title: String) -> bool {
        self.shelves
            .write(&project, &article, true, move |held| {
                held.properties.title = title.clone();
                true
            })
            .is_some()
    }

    fn label(&mut self, project: PathBuf, article: String, labels: Vec<String>) -> bool {
        let labels = label::normalize_all(labels);
        self.shelves
            .write(&project, &article, true, move |held| {
                held.properties.labels = labels.clone();
                true
            })
            .is_some()
    }

    fn archive(&mut self, project: PathBuf, article: String, archived: bool) -> bool {
        self.shelves
            .write(&project, &article, true, move |held| {
                held.properties.archived = archived;
                true
            })
            .is_some()
    }

    fn set_full_width(&mut self, project: PathBuf, article: String, wide: Option<bool>) -> bool {
        self.shelves
            .write(&project, &article, true, move |held| {
                held.properties.full_width = wide;
                true
            })
            .is_some()
    }

    fn set_comment_display(
        &mut self,
        project: PathBuf,
        article: String,
        display: Option<CommentDisplay>,
    ) -> bool {
        self.shelves
            .write(&project, &article, true, move |held| {
                held.properties.comments = display;
                true
            })
            .is_some()
    }

    fn set_cover(&mut self, project: PathBuf, article: String, cover: Option<Cover>) -> bool {
        self.start_cover(&project, &article, cover).is_ok()
    }

    fn move_to(&mut self, project: PathBuf, article: String, to: PathBuf) -> bool {
        self.start_move(&project, &article, &to).is_ok()
    }

    fn remove(&mut self, project: PathBuf, article: String) -> bool {
        if self.shelves.get(&project, &article).is_none() {
            return false;
        }
        let Ok(place) = self.place(&project, &article) else {
            return false;
        };
        if let Some(ix) = self.open_ix(&project, &article) {
            self.open.remove(ix);
        }
        if let Some((named, _)) = self.shelves.held(&project) {
            let named = named.to_path_buf();
            for moving in &mut self.moving {
                if moving.project == named && moving.id == article {
                    moving.removed = true;
                }
            }
        }
        self.shelves.forget(&project, &article, true);
        self.shelves.after(move || {
            let (store, id) = place.get();
            let _ = store.remove_article(&id);
        });
        true
    }

    fn reload(&mut self, project: PathBuf) {
        self.shelves.reload(
            &project,
            Box::new(|store| (None, <Held as Kept>::read_all(store))),
        );
    }

    fn snapshot(&mut self) -> Vec<Shelf> {
        self.shelves
            .snapshot()
            .into_iter()
            .map(|(project, articles)| Shelf { project, articles })
            .collect()
    }
}

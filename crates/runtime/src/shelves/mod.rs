//! The articles, boards, canvases and designs of the projects the runtime
//! holds, kept in memory and written on its writer: [`Shelves`], over one
//! [`Kept`] kind.
//!
//! A write changes the entry in memory, sealed with the versions its files will
//! have, puts a [`Note`] in the outbox and is saved on the writer — see
//! [`disk`]. A project not open is read off disk the first time a call names
//! it, and kept until [`Shelves::forget_closed`]. A shelf with work queued on
//! the writer is kept until that work lands. Nothing here waits for the
//! writer but [`Shelves::settle`].

use crate::shelves::disk::{Disk, Landed};
use artifact::{
    error::Error,
    project::fs,
    search::{self, Match, Query, Searchable},
    stamp,
};
use protocol::project::Relabel;
use std::{
    collections::BTreeSet,
    path::{Path, PathBuf},
    sync::{Arc, mpsc::Sender},
};

pub(crate) mod disk;

/// An edit to an entry, made again on the entry as disk holds it where a save
/// of it cannot land as it is. Answers whether it applies there.
pub(crate) type Edit<T> = Arc<dyn Fn(&mut T) -> bool + Send + Sync>;

/// What reads a project's entries off disk on the writer: the entries read,
/// every one for `None`, and what it found of them.
pub(crate) type Reader<T> =
    Box<dyn FnOnce(&fs::Project) -> (Option<BTreeSet<String>>, Vec<T>) + Send>;

/// What makes an entry in a project's store on the writer.
pub(crate) type Maker<T> = Box<dyn FnOnce(&fs::Project) -> Result<T, String> + Send>;

/// A kind of entry a project's store holds in files of its own.
pub(crate) trait Kept: Clone + Send + 'static {
    fn id(&self) -> &str;
    /// Take the versions `base` holds, as a save of this made over `base`
    /// carries them.
    fn rebase(&mut self, base: &Self);
    fn touched(&self) -> u128;
    fn touch(&mut self, at: u128);
    fn labels(&self) -> &[String];
    fn labels_mut(&mut self) -> &mut Vec<String>;
    /// Set the versions its files will have when saved as it is.
    fn seal(&mut self);
    /// Whether `other` says what this says, whenever either was written.
    fn holds_the_same(&self, other: &Self) -> bool;
    fn read(store: &fs::Project, id: &str) -> Option<Self>;
    fn read_all(store: &fs::Project) -> Vec<Self>;
    /// Write it where its version is the one on disk; [`Error::Stale`]
    /// where it is not.
    fn save(store: &fs::Project, record: &mut Self) -> Result<(), Error>;
    fn remove(store: &fs::Project, id: &str) -> Result<(), Error>;
}

/// What the shelves changed for the projects held open, in the order made.
pub(crate) enum Note<T> {
    Listed(PathBuf, Vec<T>),
    Changed(PathBuf, T),
    /// As another writer left it, or read again.
    Read(PathBuf, T),
    /// A save that did not land over another writer's change: the entry as
    /// disk holds it.
    Refused(PathBuf, T),
    Removed(PathBuf, String),
    /// What [`Shelves::make`] made, or why it did not, for the call carrying
    /// `ticket`; one made is noted as changed before it.
    Made(PathBuf, u64, Result<T, String>),
}

/// The entries of kind `T` of every project the runtime holds, and what
/// their calls changed since the last take.
pub(crate) struct Shelves<T: Kept> {
    shelves: Vec<Shelf<T>>,
    notes: Vec<Note<T>>,
    disk: Disk<T>,
}

/// One project's entries.
struct Shelf<T> {
    /// The directory as it was opened or named.
    path: PathBuf,
    /// The directory as the filesystem resolves it.
    settled: PathBuf,
    open: bool,
    store: fs::Project,
    /// Most recently written first, as last read.
    held: Vec<Live<T>>,
    /// How many entries were made or removed here.
    seq: u64,
    /// The jobs queued on the writer for it and not yet landed.
    queued: u32,
}

struct Live<T> {
    record: T,
    /// Saves of it queued on the writer and not yet landed.
    pending: u32,
}

impl<T: Kept> Shelf<T> {
    fn new(path: &Path, store: fs::Project, open: bool) -> Self {
        Self {
            path: path.to_path_buf(),
            settled: path.canonicalize().unwrap_or_else(|_| path.to_path_buf()),
            open,
            held: T::read_all(&store)
                .into_iter()
                .map(|record| Live { record, pending: 0 })
                .collect(),
            store,
            seq: 0,
            queued: 0,
        }
    }

    fn records(&self) -> Vec<T> {
        self.held.iter().map(|live| live.record.clone()).collect()
    }

    fn live(&mut self, id: &str) -> Option<&mut Live<T>> {
        self.held.iter_mut().find(|live| live.record.id() == id)
    }
}

impl<T: Kept> Shelves<T> {
    pub(crate) fn new(disk: Disk<T>) -> Self {
        Self {
            shelves: Vec::new(),
            notes: Vec::new(),
            disk,
        }
    }

    /// Hold the entries of the project opened at `path` and list them: read
    /// now where no shelf is held for it, otherwise as held and read again
    /// once the writes asked for before have landed.
    pub(crate) fn open(&mut self, path: &Path, store: fs::Project) {
        let s = match self.find(path) {
            Some(s) => {
                let shelf = &mut self.shelves[s];
                shelf.path = path.to_path_buf();
                shelf.store = store;
                shelf.open = true;
                self.reload(path, Box::new(|store| (None, T::read_all(store))));
                s
            }
            None => {
                self.shelves.push(Shelf::new(path, store, true));
                self.shelves.len() - 1
            }
        };
        let shelf = &self.shelves[s];
        self.notes
            .push(Note::Listed(shelf.path.clone(), shelf.records()));
    }

    /// Let the entries of the project opened at `path` go, once nothing is
    /// queued for it.
    pub(crate) fn close(&mut self, path: &Path) {
        if let Some(ix) = self.find(path) {
            self.shelves[ix].open = false;
        }
        self.forget_closed();
    }

    /// Let the entries of every project not open and with nothing queued
    /// go, to be read again off disk when next named.
    pub(crate) fn forget_closed(&mut self) {
        self.shelves.retain(|shelf| shelf.open || shelf.queued > 0);
    }

    /// The notes made since the last take, in the order they were made.
    pub(crate) fn take_notes(&mut self) -> Vec<Note<T>> {
        self.land();
        std::mem::take(&mut self.notes)
    }

    pub(crate) fn changed(&self) -> bool {
        !self.notes.is_empty()
    }

    /// The entries held open, by project.
    pub(crate) fn snapshot(&mut self) -> Vec<(PathBuf, Vec<T>)> {
        self.land();
        self.shelves
            .iter()
            .filter(|shelf| shelf.open)
            .map(|shelf| (shelf.path.clone(), shelf.records()))
            .collect()
    }

    /// Take what the writer left.
    pub(crate) fn land(&mut self) {
        for landed in self.disk.take() {
            if let Some(s) = self.find(landed.root()) {
                let shelf = &mut self.shelves[s];
                shelf.queued = shelf.queued.saturating_sub(1);
            }
            match landed {
                Landed::Saved { root, id } => {
                    if let Some((_, live)) = self.live(&root, &id) {
                        live.pending = live.pending.saturating_sub(1);
                    }
                }
                Landed::Remade { root, record } => {
                    let Some((path, live)) = self.live(&root, record.id()) else {
                        continue;
                    };
                    live.pending = live.pending.saturating_sub(1);
                    if live.pending > 0 {
                        continue;
                    }
                    if live.record.holds_the_same(&record) {
                        live.record.rebase(&record);
                        continue;
                    }
                    live.record = record.clone();
                    if let Some(path) = path {
                        self.notes.push(Note::Read(path, record));
                    }
                }
                Landed::Refused { root, id, record } => {
                    let Some((path, live)) = self.live(&root, &id) else {
                        continue;
                    };
                    live.pending = live.pending.saturating_sub(1);
                    let Some(record) = record else {
                        continue;
                    };
                    live.record = record.clone();
                    if let Some(path) = path {
                        self.notes.push(Note::Refused(path, record));
                    }
                }
                Landed::Read {
                    root,
                    ids,
                    records,
                    seq,
                } => self.read(&root, ids, records, seq),
                Landed::Removed { .. } => {}
                Landed::Made { root, ticket, made } => {
                    let path = match self.find(&root) {
                        Some(s) => {
                            if let Ok(record) = &made {
                                self.hold(s, record.clone());
                            }
                            self.shelves[s].path.clone()
                        }
                        None => root,
                    };
                    self.notes.push(Note::Made(path, ticket, made));
                }
            }
        }
    }

    /// Take what a read off disk found.
    fn read(&mut self, root: &Path, ids: Option<BTreeSet<String>>, records: Vec<T>, seq: u64) {
        let Some(s) = self.find(root) else {
            return;
        };
        let shelf = &mut self.shelves[s];
        let current = shelf.seq == seq;
        let found: BTreeSet<String> = records
            .iter()
            .map(|record| record.id().to_owned())
            .collect();
        let mut listed = false;
        for record in records {
            let open = shelf.open.then(|| shelf.path.clone());
            match shelf.live(record.id()) {
                Some(live) => {
                    if live.pending > 0 {
                        continue;
                    }
                    if live.record.holds_the_same(&record) {
                        live.record.rebase(&record);
                        continue;
                    }
                    live.record = record.clone();
                    if let Some(path) = open {
                        self.notes.push(Note::Read(path, record));
                    }
                }
                None if current => {
                    shelf.held.push(Live { record, pending: 0 });
                    listed = true;
                }
                None => {}
            }
        }
        if current {
            let before = shelf.held.len();
            shelf.held.retain(|live| {
                found.contains(live.record.id())
                    || ids
                        .as_ref()
                        .is_some_and(|ids| !ids.contains(live.record.id()))
            });
            listed |= before != shelf.held.len();
        }
        if listed && shelf.open {
            shelf
                .held
                .sort_by_key(|live| std::cmp::Reverse(live.record.touched()));
            self.notes
                .push(Note::Listed(shelf.path.clone(), shelf.records()));
        }
    }

    /// The live entry `id` of the shelf held for `root`, and the project's
    /// path where it is held open.
    fn live(&mut self, root: &Path, id: &str) -> Option<(Option<PathBuf>, &mut Live<T>)> {
        let s = self.find(root)?;
        let shelf = &mut self.shelves[s];
        let open = shelf.open.then(|| shelf.path.clone());
        Some((open, shelf.live(id)?))
    }

    /// The shelf held for the project at `path`, by either spelling of it.
    fn find(&self, path: &Path) -> Option<usize> {
        let at = |path: &Path| {
            self.shelves
                .iter()
                .position(|shelf| shelf.path == path || shelf.settled == path)
        };
        at(path).or_else(|| at(&path.canonicalize().ok()?))
    }

    /// The shelf for the project at `path`, read off disk where none is held.
    /// Refused where there is no directory there.
    fn shelf(&mut self, path: &Path) -> Result<usize, String> {
        if let Some(ix) = self.find(path) {
            return Ok(ix);
        }
        if !path.is_dir() {
            return Err(format!("no directory at {}", path.display()));
        }
        self.shelves
            .push(Shelf::new(path, fs::Project::new(path), false));
        Ok(self.shelves.len() - 1)
    }

    /// The projects held open, as each was opened.
    pub(crate) fn opened(&self) -> impl Iterator<Item = &Path> {
        self.shelves
            .iter()
            .filter(|shelf| shelf.open)
            .map(|shelf| shelf.path.as_path())
    }

    /// The project at `path` as its shelf names it, and the entries held for
    /// it, where a shelf is held. Nothing is read off disk.
    pub(crate) fn held(&self, path: &Path) -> Option<(&Path, impl Iterator<Item = &T>)> {
        let shelf = &self.shelves[self.find(path)?];
        Some((
            shelf.path.as_path(),
            shelf.held.iter().map(|live| &live.record),
        ))
    }

    /// Send every match of `query` in the entries held for the project at
    /// `path` to `found`. `false` where no shelf is held for it.
    pub(crate) fn search(&self, path: &Path, query: &Query, found: &Sender<Match>) -> bool
    where
        T: Searchable,
    {
        let Some((_, mut held)) = self.held(path) else {
            return false;
        };
        held.all(|record| search::one(record, query, found));
        true
    }

    /// The store of the project at `path`.
    pub(crate) fn store(&mut self, path: &Path) -> Result<fs::Project, String> {
        let s = self.shelf(path)?;
        Ok(self.shelves[s].store.clone())
    }

    /// The entries of the project at `path`, most recently written first.
    pub(crate) fn list(&mut self, path: &Path) -> Result<Vec<T>, String> {
        let s = self.shelf(path)?;
        Ok(self.shelves[s].records())
    }

    /// Entry `id` of the project at `path`.
    pub(crate) fn get(&mut self, path: &Path, id: &str) -> Option<&T> {
        let s = self.shelf(path).ok()?;
        self.shelves[s]
            .held
            .iter()
            .map(|live| &live.record)
            .find(|record| record.id() == id)
    }

    /// Hold `record`, just made in the project at `path`, listed first.
    pub(crate) fn add(&mut self, path: &Path, record: T) -> Result<(), String> {
        let s = self.shelf(path)?;
        self.hold(s, record);
        Ok(())
    }

    /// Hold `record`, just made on shelf `s`, listed first.
    fn hold(&mut self, s: usize, record: T) {
        let shelf = &mut self.shelves[s];
        shelf.seq += 1;
        shelf.held.insert(
            0,
            Live {
                record: record.clone(),
                pending: 0,
            },
        );
        if shelf.open {
            self.notes.push(Note::Changed(shelf.path.clone(), record));
        }
    }

    /// Make an entry in the project at `path` with `maker` on the writer,
    /// after the writes asked for before, noted as made for `ticket`.
    pub(crate) fn make(&mut self, path: &Path, ticket: u64, maker: Maker<T>) {
        match self.shelf(path) {
            Ok(s) => {
                let shelf = &mut self.shelves[s];
                shelf.queued += 1;
                self.disk
                    .make(shelf.store.clone(), shelf.path.clone(), ticket, maker);
            }
            Err(error) => self
                .notes
                .push(Note::Made(path.to_path_buf(), ticket, Err(error))),
        }
    }

    /// Change entry `id` of the project at `path` with `edit`, and save it
    /// where that changed it: made again on the entry as disk holds it over
    /// another writer's change where `remake`, refused there otherwise.
    /// Answers the entry as it is now, or `None` where the project holds no
    /// such entry or `edit` does not apply.
    pub(crate) fn write(
        &mut self,
        path: &Path,
        id: &str,
        remake: bool,
        edit: impl Fn(&mut T) -> bool + Send + Sync + 'static,
    ) -> Option<T> {
        let s = self.shelf(path).ok()?;
        let shelf = &mut self.shelves[s];
        let live = shelf.live(id)?;
        let mut next = live.record.clone();
        if !edit(&mut next) {
            return None;
        }
        next.seal();
        if next.holds_the_same(&live.record) {
            return Some(live.record.clone());
        }
        next.touch(stamp::now());
        let mut saved = next.clone();
        saved.rebase(&live.record);
        live.record = next.clone();
        live.pending += 1;
        shelf.queued += 1;
        let edit: Option<Edit<T>> = remake.then(|| Arc::new(edit) as Edit<T>);
        self.disk
            .save(shelf.store.clone(), shelf.path.clone(), saved, edit);
        if shelf.open {
            self.notes
                .push(Note::Changed(shelf.path.clone(), next.clone()));
        }
        Some(next)
    }

    /// Change entry `id` of the project at `path` in memory alone with
    /// `refresh`, noted as read again.
    pub(crate) fn refresh(&mut self, path: &Path, id: &str, refresh: impl FnOnce(&mut T)) -> bool {
        let Ok(s) = self.shelf(path) else {
            return false;
        };
        let shelf = &mut self.shelves[s];
        let open = shelf.open.then(|| shelf.path.clone());
        let Some(live) = shelf.live(id) else {
            return false;
        };
        refresh(&mut live.record);
        if let Some(path) = open {
            self.notes.push(Note::Read(path, live.record.clone()));
        }
        true
    }

    /// Delete entry `id` of the project at `path`, after the writes asked for
    /// before.
    pub(crate) fn remove(&mut self, path: &Path, id: &str) -> bool {
        let Ok(s) = self.shelf(path) else {
            return false;
        };
        let shelf = &mut self.shelves[s];
        let before = shelf.held.len();
        shelf.held.retain(|live| live.record.id() != id);
        if before == shelf.held.len() {
            return false;
        }
        shelf.seq += 1;
        shelf.queued += 1;
        self.disk
            .remove(shelf.store.clone(), shelf.path.clone(), id.to_owned());
        if shelf.open {
            self.notes
                .push(Note::Removed(shelf.path.clone(), id.to_owned()));
        }
        true
    }

    /// Let entry `id` of the project at `path` go, its files left where they
    /// are, noted as removed where `removed` and the project is open.
    pub(crate) fn forget(&mut self, path: &Path, id: &str, removed: bool) -> bool {
        let Some(s) = self.find(path) else {
            return false;
        };
        let shelf = &mut self.shelves[s];
        let before = shelf.held.len();
        shelf.held.retain(|live| live.record.id() != id);
        if before == shelf.held.len() {
            return false;
        }
        shelf.seq += 1;
        if removed && shelf.open {
            self.notes
                .push(Note::Removed(shelf.path.clone(), id.to_owned()));
        }
        true
    }

    /// Block until every job queued on the writer has run.
    pub(crate) fn settle(&self) {
        self.disk.settle();
    }

    /// Run `job` on the writer, after the writes asked for before.
    pub(crate) fn after(&self, job: impl FnOnce() + Send + 'static) {
        self.disk.after(job);
    }

    /// Read entries of the project at `path` with `reader`, once the writes
    /// asked for before have landed.
    pub(crate) fn reload(&mut self, path: &Path, reader: Reader<T>) {
        let Some(s) = self.find(path) else {
            return;
        };
        let shelf = &mut self.shelves[s];
        shelf.queued += 1;
        self.disk
            .read(shelf.store.clone(), shelf.path.clone(), shelf.seq, reader);
    }

    /// Apply `relabel` to every entry of every open project.
    pub(crate) fn relabel(&mut self, relabel: &Relabel) {
        let changed: Vec<(PathBuf, String, Vec<String>)> = self
            .shelves
            .iter()
            .filter(|shelf| shelf.open)
            .flat_map(|shelf| {
                shelf.held.iter().filter_map(|live| {
                    Some((
                        shelf.path.clone(),
                        live.record.id().to_owned(),
                        relabel.apply(live.record.labels())?,
                    ))
                })
            })
            .collect();
        for (path, id, labels) in changed {
            self.write(&path, &id, true, move |record| {
                *record.labels_mut() = labels.clone();
                true
            });
        }
    }
}

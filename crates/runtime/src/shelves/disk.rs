//! The files of a kept kind, written and read on the runtime's writer in the
//! order asked for.
//!
//! A save carries the version disk held when the runtime made its edit. Where
//! disk holds another — another writer's — the save's edit is made again on
//! the entry as disk holds it and lands as [`Landed::Remade`], or, with no
//! edit to make again or one that does not apply there, lands as
//! [`Landed::Refused`] with the entry as disk holds it.

use crate::{
    shelves::{Edit, Kept, Maker, Reader},
    worker::Worker,
};
use artifact::{error::Error, project::fs};
use std::{
    collections::BTreeSet,
    path::{Path, PathBuf},
    sync::{Arc, Mutex, MutexGuard, PoisonError},
};
use tokio::sync::Notify;

/// What the writer left for the runtime.
pub(crate) enum Landed<T> {
    Saved {
        root: PathBuf,
        id: String,
    },
    /// An edit made again over another writer's change: the entry as disk
    /// holds it now.
    Remade {
        root: PathBuf,
        record: T,
    },
    /// A save that did not land; the entry as disk holds it, where it does.
    Refused {
        root: PathBuf,
        id: String,
        record: Option<T>,
    },
    /// The entries a read found. `ids` are the entries read, every one for
    /// `None`; `seq` is the shelf's count of entries made and removed when
    /// the read was asked for.
    Read {
        root: PathBuf,
        ids: Option<BTreeSet<String>>,
        records: Vec<T>,
        seq: u64,
    },
    /// What a maker made, or why it did not, for the call carrying `ticket`.
    Made {
        root: PathBuf,
        ticket: u64,
        made: Result<T, String>,
    },
    /// An entry deleted, or left where the delete failed.
    Removed {
        root: PathBuf,
    },
}

impl<T> Landed<T> {
    /// The project it landed for, as the shelf asking named it.
    pub(crate) fn root(&self) -> &Path {
        match self {
            Self::Saved { root, .. }
            | Self::Remade { root, .. }
            | Self::Refused { root, .. }
            | Self::Read { root, .. }
            | Self::Made { root, .. }
            | Self::Removed { root } => root,
        }
    }
}

pub(crate) struct Disk<T> {
    writer: Worker,
    landed: Arc<Mutex<Vec<Landed<T>>>>,
    wake: Arc<Notify>,
}

impl<T> Clone for Disk<T> {
    fn clone(&self) -> Self {
        Self {
            writer: self.writer.clone(),
            landed: self.landed.clone(),
            wake: self.wake.clone(),
        }
    }
}

impl<T: Kept> Disk<T> {
    pub(crate) fn new(writer: Worker, wake: Arc<Notify>) -> Self {
        Self {
            writer,
            landed: Arc::default(),
            wake,
        }
    }

    /// What the writer left since the last take.
    pub(crate) fn take(&self) -> Vec<Landed<T>> {
        std::mem::take(&mut *lock(&self.landed))
    }

    /// Save `record`, whose version is the one disk held when `edit` made it.
    pub(crate) fn save(&self, store: fs::Project, root: PathBuf, record: T, edit: Option<Edit<T>>) {
        let this = self.clone();
        self.writer.queue(move || {
            let id = record.id().to_owned();
            let mut copy = record;
            let landed = match T::save(&store, &mut copy) {
                Ok(()) => Landed::Saved { root, id },
                Err(Error::Stale) => {
                    let mut fresh = T::read(&store, &id);
                    let remade = match (&mut fresh, edit) {
                        (Some(fresh), Some(edit)) => edit(fresh) && T::save(&store, fresh).is_ok(),
                        _ => false,
                    };
                    match (remade, fresh) {
                        (true, Some(record)) => Landed::Remade { root, record },
                        _ => Landed::Refused {
                            record: T::read(&store, &id),
                            root,
                            id,
                        },
                    }
                }
                Err(_) => Landed::Refused {
                    record: T::read(&store, &id),
                    root,
                    id,
                },
            };
            this.land(landed);
        });
    }

    /// Delete entry `id` and retire its number, as [`Landed::Removed`] under
    /// `root`.
    pub(crate) fn remove(&self, store: fs::Project, root: PathBuf, id: String) {
        let this = self.clone();
        self.writer.queue(move || {
            let _ = T::remove(&store, &id);
            this.land(Landed::Removed { root });
        });
    }

    pub(crate) fn after(&self, job: impl FnOnce() + Send + 'static) {
        self.writer.queue(job);
    }

    pub(crate) fn settle(&self) {
        self.writer.settle();
    }

    /// Make an entry with `maker`, as [`Landed::Made`] under `root`.
    pub(crate) fn make(&self, store: fs::Project, root: PathBuf, ticket: u64, maker: Maker<T>) {
        let this = self.clone();
        self.writer.queue(move || {
            let made = maker(&store);
            this.land(Landed::Made { root, ticket, made });
        });
    }

    /// Read entries with `reader`, as [`Landed::Read`] under `root`.
    pub(crate) fn read(&self, store: fs::Project, root: PathBuf, seq: u64, reader: Reader<T>) {
        let this = self.clone();
        self.writer.queue(move || {
            let (ids, records) = reader(&store);
            this.land(Landed::Read {
                root,
                ids,
                records,
                seq,
            });
        });
    }

    fn land(&self, landed: Landed<T>) {
        lock(&self.landed).push(landed);
        self.wake.notify_one();
    }
}

/// `mutex`, held, whether or not a holder panicked.
fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

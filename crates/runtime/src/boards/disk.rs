//! The boards' files, written and read on the runtime's writer in the order
//! asked for.
//!
//! Each board's directory is remembered as this runtime last read or wrote
//! it, with a generation: the count of times what the runtime holds of it was
//! replaced from disk. A save carries the generation the runtime held when it
//! made the edit. A save from an older generation, or one the store refuses as
//! [`Error::Stale`], makes its edit again on the board as it is on disk, and
//! what that leaves lands for the runtime under a newer generation.

use crate::worker::Worker;
use artifact::{
    board::Board,
    error::Error,
    project::{Project as _, fs},
};
use std::{
    collections::{BTreeSet, HashMap},
    path::PathBuf,
    sync::{Arc, Mutex, MutexGuard, PoisonError},
};
use tokio::sync::Notify;

/// An edit to a board, made again on the board on disk where a save of it
/// cannot land as it is.
pub(crate) type Edit = Arc<dyn Fn(&mut Board) + Send + Sync>;

/// What the writer left for the runtime.
pub(crate) enum Landed {
    /// A board an edit was made again on, as it is on disk now.
    Saved {
        root: PathBuf,
        board: Box<Board>,
        generation: u64,
    },
    /// The boards a read found. `ids` are the boards read, every one for
    /// `None`; `seq` is the shelf's count of boards made and removed when
    /// the read was asked for.
    Read {
        root: PathBuf,
        ids: Option<BTreeSet<String>>,
        boards: Vec<(Board, u64)>,
        seq: u64,
    },
}

type Mirror = HashMap<PathBuf, (u64, Board)>;

#[derive(Clone)]
pub(crate) struct Disk {
    writer: Worker,
    /// Each board by its directory, as last read or written here, and the
    /// generation it is of.
    mirror: Arc<Mutex<Mirror>>,
    landed: Arc<Mutex<Vec<Landed>>>,
    wake: Arc<Notify>,
}

impl Disk {
    pub(crate) fn new(writer: Worker, wake: Arc<Notify>) -> Self {
        Self {
            writer,
            mirror: Arc::default(),
            landed: Arc::default(),
            wake,
        }
    }

    /// What the writer left since the last take.
    pub(crate) fn take(&self) -> Vec<Landed> {
        std::mem::take(&mut *lock(&self.landed))
    }

    /// Block until every write asked for so far is on disk.
    pub(crate) fn settle(&self) {
        self.writer.settle();
    }

    /// Save `board`, edited by `edit` from what generation `generation` of it
    /// held.
    pub(crate) fn save(&self, store: fs::Project, board: Board, generation: u64, edit: Edit) {
        let this = self.clone();
        self.writer.queue(move || {
            let key = store.board_dir(&board.id);
            let mut mirror = lock(&this.mirror);
            let held = mirror.get(&key).map(|(held, _)| *held).unwrap_or(0);
            if held <= generation {
                let mut copy = board.clone();
                if let Some((_, saved)) = mirror.get(&key) {
                    copy.take_versions(saved);
                }
                match store.save_board(&mut copy) {
                    Err(Error::Stale) => {}
                    Err(_) => return,
                    Ok(()) => {
                        mirror.insert(key, (generation, copy));
                        return;
                    }
                }
            }
            let Some(mut fresh) = store.board(&board.id) else {
                return;
            };
            edit(&mut fresh);
            let _ = store.save_board(&mut fresh);
            let generation = held.max(generation) + 1;
            mirror.insert(key, (generation, fresh.clone()));
            drop(mirror);
            this.land(Landed::Saved {
                root: store.root().to_path_buf(),
                board: Box::new(fresh),
                generation,
            });
        });
    }

    /// Delete board `id` and retire its number.
    pub(crate) fn remove(&self, store: fs::Project, id: String) {
        let mirror = self.mirror.clone();
        self.writer.queue(move || {
            lock(&mirror).remove(&store.board_dir(&id));
            let _ = store.remove_board(&id);
        });
    }

    /// Copy card `card`'s files to where it lands, as
    /// [`fs::Project::carry_card_files`] does.
    pub(crate) fn carry_files(
        &self,
        store: fs::Project,
        (board, card): (String, String),
        to: fs::Project,
        (to_board, to_card): (String, String),
    ) {
        self.writer.queue(move || {
            let _ = store.carry_card_files(&board, &card, &to, &to_board, &to_card);
        });
    }

    /// Read boards `ids` of `store`, or every one, as [`Landed::Read`] under
    /// `root`.
    pub(crate) fn read(
        &self,
        store: fs::Project,
        root: PathBuf,
        ids: Option<BTreeSet<String>>,
        seq: u64,
    ) {
        let this = self.clone();
        self.writer.queue(move || {
            let named = ids.as_ref().map(|ids| {
                ids.iter()
                    .filter_map(|id| store.board(id))
                    .collect::<Vec<_>>()
            });
            // A board short of a key or ids is minted by the whole read.
            let unsettled = named.as_ref().is_some_and(|named| {
                named
                    .iter()
                    .any(|board| board.key.is_empty() || board.clone().mint_ids())
            });
            let (ids, read) = match named {
                Some(named) if !unsettled => (ids, named),
                _ => (None, store.boards()),
            };
            let mut mirror = lock(&this.mirror);
            let boards = read
                .into_iter()
                .map(|board| {
                    let key = store.board_dir(&board.id);
                    let generation = match mirror.get(&key) {
                        Some((held, saved)) if saved.holds_the_same(&board) => {
                            return (board, *held);
                        }
                        Some((held, _)) => held + 1,
                        None => 1,
                    };
                    mirror.insert(key, (generation, board.clone()));
                    (board, generation)
                })
                .collect();
            drop(mirror);
            this.land(Landed::Read {
                root,
                ids,
                boards,
                seq,
            });
        });
    }

    fn land(&self, landed: Landed) {
        lock(&self.landed).push(landed);
        self.wake.notify_one();
    }
}

/// `mutex`, held, whether or not a holder panicked.
pub(crate) fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

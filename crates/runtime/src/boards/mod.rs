//! The boards of the projects the runtime holds, and every write to them:
//! `protocol::boards`, answered by [`Boards`].
//!
//! A write changes the board in memory, puts its event in the outbox and is
//! saved on the runtime's writer — see [`disk`]. A project not open is read
//! off disk the first time a call names it, once the writes asked for before
//! have landed, and kept until [`Boards::forget_closed`].

use crate::boards::disk::{Disk, Landed};
use artifact::{
    board::{
        self, Board, Card, Landed as Carried, Page, View,
        blocking::{self, Counterpart, Edit, Found, Place},
        key,
    },
    error::{Act, Error},
    label,
    project::{Project as _, fs},
    reference, stamp,
};
use protocol::{
    board::{Event, Held, Shelf as Listed},
    boards::Handler,
    project::Relabel,
};
use std::{
    collections::BTreeSet,
    path::{Path, PathBuf},
    sync::Arc,
};

pub(crate) mod disk;

/// The boards of every project the runtime holds, and what their calls
/// changed since the last take.
pub struct Boards {
    shelves: Vec<Shelf>,
    events: Vec<Event>,
    disk: Disk,
}

/// One project's boards.
struct Shelf {
    /// The directory as it was opened or named.
    path: PathBuf,
    /// The directory as the filesystem resolves it.
    settled: PathBuf,
    open: bool,
    store: fs::Project,
    /// Most recently written first, as last read.
    boards: Vec<Live>,
    /// How many boards were made or removed here.
    seq: u64,
}

struct Live {
    board: Board,
    /// How many times this board was replaced from disk — see [`disk`].
    generation: u64,
}

impl Shelf {
    fn new(path: &Path, store: fs::Project, open: bool) -> Self {
        Self {
            path: path.to_path_buf(),
            settled: path.canonicalize().unwrap_or_else(|_| path.to_path_buf()),
            open,
            boards: store
                .boards()
                .into_iter()
                .map(|board| Live {
                    board,
                    generation: 0,
                })
                .collect(),
            store,
            seq: 0,
        }
    }

    fn listed(&self) -> Listed {
        Listed {
            project: self.path.clone(),
            boards: self
                .boards
                .iter()
                .map(|live| Held::from(&live.board))
                .collect(),
        }
    }

    fn board(&self, id: &str) -> Option<&Board> {
        self.boards
            .iter()
            .map(|live| &live.board)
            .find(|board| board.id == id)
    }

    fn held(&self) -> Vec<Board> {
        self.boards.iter().map(|live| live.board.clone()).collect()
    }
}

impl Boards {
    pub(crate) fn new(disk: Disk) -> Self {
        Self {
            shelves: Vec::new(),
            events: Vec::new(),
            disk,
        }
    }

    /// Hold the boards of the project opened at `path`, read now, and list
    /// them.
    pub(crate) fn open(&mut self, path: &Path, store: fs::Project) {
        if let Some(ix) = self.find(path) {
            self.shelves.remove(ix);
        }
        self.disk.settle();
        let shelf = Shelf::new(path, store, true);
        self.events.push(Event::Listed(shelf.listed()));
        self.shelves.push(shelf);
    }

    /// Let the boards of the project opened at `path` go.
    pub(crate) fn close(&mut self, path: &Path) {
        if let Some(ix) = self.find(path) {
            self.shelves.remove(ix);
        }
    }

    /// Let the boards of every project not open go, to be read again off
    /// disk when next named.
    pub fn forget_closed(&mut self) {
        self.shelves.retain(|shelf| shelf.open);
    }

    /// The events made since the last take, in the order they were made.
    pub(crate) fn take_events(&mut self) -> Vec<Event> {
        self.land();
        std::mem::take(&mut self.events)
    }

    /// Whether events wait for a take.
    pub fn changed(&self) -> bool {
        !self.events.is_empty()
    }

    /// Take what the writer left: boards made again over another writer's
    /// change, and reads off disk.
    pub(crate) fn land(&mut self) {
        for landed in self.disk.take() {
            match landed {
                Landed::Saved {
                    root,
                    board,
                    generation,
                } => {
                    if let Some(s) = self.find(&root) {
                        self.adopt(s, *board, generation);
                    }
                }
                Landed::Read {
                    root,
                    ids,
                    boards,
                    seq,
                } => {
                    let Some(s) = self.find(&root) else {
                        continue;
                    };
                    let current = self.shelves[s].seq == seq;
                    let mut listed = false;
                    let found: BTreeSet<String> =
                        boards.iter().map(|(board, _)| board.id.clone()).collect();
                    for (board, generation) in boards {
                        if self.shelves[s].board(&board.id).is_some() {
                            self.adopt(s, board, generation);
                        } else if current {
                            self.shelves[s].boards.push(Live { board, generation });
                            listed = true;
                        }
                    }
                    if current {
                        let before = self.shelves[s].boards.len();
                        self.shelves[s].boards.retain(|live| {
                            found.contains(&live.board.id)
                                || ids
                                    .as_ref()
                                    .is_some_and(|ids| !ids.contains(&live.board.id))
                        });
                        listed |= before != self.shelves[s].boards.len();
                    }
                    if listed && self.shelves[s].open {
                        self.shelves[s]
                            .boards
                            .sort_by_key(|live| std::cmp::Reverse(live.board.touched));
                        self.events.push(Event::Listed(self.shelves[s].listed()));
                    }
                }
            }
        }
    }

    /// Take `board` as disk holds it, where it is of a newer generation than
    /// the one held.
    fn adopt(&mut self, s: usize, board: Board, generation: u64) {
        let shelf = &mut self.shelves[s];
        let Some(live) = shelf
            .boards
            .iter_mut()
            .find(|live| live.board.id == board.id)
        else {
            return;
        };
        if generation <= live.generation {
            return;
        }
        live.generation = generation;
        if live.board.holds_the_same(&board) {
            return;
        }
        live.board = board;
        if shelf.open {
            self.events.push(Event::Read {
                project: shelf.path.clone(),
                board: Held::from(&live.board),
            });
        }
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
    /// `None` where there is no directory there.
    fn shelf(&mut self, path: &Path) -> Option<usize> {
        if let Some(ix) = self.find(path) {
            return Some(ix);
        }
        if !path.is_dir() {
            return None;
        }
        self.disk.settle();
        self.shelves
            .push(Shelf::new(path, fs::Project::new(path), false));
        Some(self.shelves.len() - 1)
    }

    /// The shelf of the project at `path` and board `id` on it.
    fn at(&mut self, path: &Path, id: &str) -> Option<(usize, &Board)> {
        let s = self.shelf(path)?;
        Some((s, self.shelves[s].board(id)?))
    }

    /// Change board `id` of shelf `s` with `edit`, and save it where that
    /// changed it. Says whether the shelf holds the board.
    fn write(
        &mut self,
        s: usize,
        id: &str,
        edit: impl Fn(&mut Board) + Send + Sync + 'static,
    ) -> bool {
        let shelf = &mut self.shelves[s];
        let Some(live) = shelf.boards.iter_mut().find(|live| live.board.id == id) else {
            return false;
        };
        let before = live.board.clone();
        edit(&mut live.board);
        if live.board == before {
            return true;
        }
        live.board.touched = stamp::now();
        if shelf.open {
            self.events.push(Event::Changed {
                project: shelf.path.clone(),
                board: Held::from(&live.board),
            });
        }
        self.disk.save(
            shelf.store.clone(),
            live.board.clone(),
            live.generation,
            Arc::new(edit),
        );
        true
    }

    /// Lay `edits` on the boards they land on.
    fn write_edits(&mut self, edits: Vec<Edit>) {
        let edits = Arc::new(edits);
        for (path, id) in blocking::boards(&edits) {
            let Some(s) = self.find(&path) else {
                continue;
            };
            let edits = edits.clone();
            self.write(s, &id, move |board| {
                blocking::apply(&edits, &path, board);
            });
        }
    }

    /// Where card `card` of board `board` on shelf `s` is, and the cards its
    /// lists name.
    fn card_ends(&self, s: usize, board: &str, card: &str) -> Option<(Place, Vec<Counterpart>)> {
        let shelf = &self.shelves[s];
        let board = shelf.board(board)?;
        let card = board.card(card)?;
        let place = Place::of(&shelf.path, board, card)?;
        let others = blocking::counterparts(self, &shelf.path, card);
        Some((place, others))
    }

    /// [`Self::card_ends`] for every card of board `board`, with each card's
    /// id.
    fn board_ends(&self, s: usize, board: &str) -> Vec<(Place, String, Vec<Counterpart>)> {
        let Some(held) = self.shelves[s].board(board) else {
            return Vec::new();
        };
        held.columns
            .iter()
            .flat_map(|column| &column.cards)
            .filter_map(|card| {
                let (place, others) = self.card_ends(s, board, &card.id)?;
                Some((place, card.id.clone(), others))
            })
            .collect()
    }

    /// Apply `relabel` to every board of every open project.
    pub(crate) fn relabel(&mut self, relabel: &Relabel) {
        for s in 0..self.shelves.len() {
            if !self.shelves[s].open {
                continue;
            }
            let changed: Vec<(String, Vec<String>)> = self.shelves[s]
                .boards
                .iter()
                .filter_map(|live| {
                    Some((live.board.id.clone(), relabel.apply(&live.board.labels)?))
                })
                .collect();
            for (id, labels) in changed {
                self.write(s, &id, move |board| board.labels = labels.clone());
            }
        }
    }
}

impl blocking::Shelf for Boards {
    fn project(&self, from: &Path, name: Option<&str>) -> Option<PathBuf> {
        let Some(name) = name else {
            return Some(from.to_path_buf());
        };
        let mut named = self
            .shelves
            .iter()
            .filter(|shelf| shelf.open && reference::names(&shelf.path, name));
        match (named.next(), named.next()) {
            (Some(one), None) => Some(one.path.clone()),
            _ => None,
        }
    }

    fn card(&self, project: &Path, key: &str, handle: u64) -> Option<Found> {
        let shelf = &self.shelves[self.find(project)?];
        let board = shelf
            .boards
            .iter()
            .map(|live| &live.board)
            .find(|board| board.keyed(key))?;
        Some(Found {
            board: board.id.clone(),
            key: board.key.clone(),
            card: board.card_at(handle)?.id.clone(),
        })
    }
}

impl Handler for Boards {
    fn list(&mut self, project: PathBuf) -> Result<Vec<Held>, String> {
        let s = self
            .shelf(&project)
            .ok_or_else(|| format!("no directory at {}", project.display()))?;
        Ok(self.shelves[s]
            .boards
            .iter()
            .map(|live| Held::from(&live.board))
            .collect())
    }

    fn create(
        &mut self,
        project: PathBuf,
        name: String,
        key: String,
        view: View,
    ) -> Result<Held, String> {
        let s = self
            .shelf(&project)
            .ok_or_else(|| format!("no directory at {}", project.display()))?;
        let key = key::claim(&key, &self.shelves[s].held(), None).map_err(|e| e.to_string())?;
        let shelf = &mut self.shelves[s];
        let board = shelf
            .store
            .create_board(name.trim(), &key, view)
            .map_err(|e| Error::failed("the board", Act::Written, e).to_string())?;
        shelf.seq += 1;
        let held = Held::from(&board);
        shelf.boards.insert(
            0,
            Live {
                board,
                generation: 0,
            },
        );
        if shelf.open {
            self.events.push(Event::Changed {
                project: shelf.path.clone(),
                board: held.clone(),
            });
        }
        Ok(held)
    }

    fn rename(
        &mut self,
        project: PathBuf,
        board: String,
        name: String,
        key: Option<String>,
    ) -> Result<(), String> {
        let Some((s, held)) = self.at(&project, &board) else {
            return Err(format!("no board {board} in this project"));
        };
        let was = held.key.clone();
        let key = match key {
            Some(key) => key::claim(&key, &self.shelves[s].held(), Some(&board))
                .map_err(|e| e.to_string())?,
            None => was.clone(),
        };
        // Found under the old key: every card naming one of this board's
        // cards names it again under the new one.
        let ends = match key != was {
            true => self.board_ends(s, &board),
            false => Vec::new(),
        };
        let name = name.trim().to_owned();
        let keyed = key.clone();
        self.write(s, &board, move |held| {
            held.name = name.clone();
            held.key = keyed.clone();
        });
        let edits = ends
            .iter()
            .flat_map(|(from, card, others)| {
                let to = Place {
                    key: key.clone(),
                    ..from.clone()
                };
                blocking::moved(from, &to, &board, card, others)
            })
            .collect();
        self.write_edits(edits);
        Ok(())
    }

    fn describe(&mut self, project: PathBuf, board: String, description: String) -> bool {
        let Some((s, _)) = self.at(&project, &board) else {
            return false;
        };
        self.write(s, &board, move |held| {
            held.description = description.clone()
        })
    }

    fn label(&mut self, project: PathBuf, board: String, labels: Vec<String>) -> bool {
        let Some((s, _)) = self.at(&project, &board) else {
            return false;
        };
        let labels = label::normalize_all(labels);
        self.write(s, &board, move |held| held.labels = labels.clone())
    }

    fn archive(&mut self, project: PathBuf, board: String, archived: bool) -> bool {
        let Some((s, _)) = self.at(&project, &board) else {
            return false;
        };
        self.write(s, &board, move |held| held.archived = archived)
    }

    fn set_view(&mut self, project: PathBuf, board: String, view: View) -> bool {
        let Some((s, _)) = self.at(&project, &board) else {
            return false;
        };
        self.write(s, &board, move |held| held.view = view)
    }

    fn remove(&mut self, project: PathBuf, board: String) -> bool {
        let Some((s, _)) = self.at(&project, &board) else {
            return false;
        };
        let edits = self
            .board_ends(s, &board)
            .into_iter()
            .flat_map(|(place, _, others)| blocking::forget(&place, &others))
            .collect();
        let shelf = &mut self.shelves[s];
        shelf.boards.retain(|live| live.board.id != board);
        shelf.seq += 1;
        self.disk.remove(shelf.store.clone(), board.clone());
        if shelf.open {
            self.events.push(Event::Removed {
                project: shelf.path.clone(),
                board,
            });
        }
        self.write_edits(edits);
        true
    }

    fn add_column(
        &mut self,
        project: PathBuf,
        board: String,
        name: String,
        beside: Option<String>,
        after: bool,
    ) -> Option<String> {
        let (s, held) = self.at(&project, &board)?;
        let mut probe = held.clone();
        let column = match &beside {
            Some(beside) => probe.add_column_beside(&name, beside, after)?.clone(),
            None => probe.add_column(&name).clone(),
        };
        let id = column.id.clone();
        self.write(s, &board, move |held| {
            if held.column(&column.id).is_some() {
                return;
            }
            let at = beside
                .as_ref()
                .and_then(|beside| held.columns.iter().position(|column| column.id == *beside))
                .map_or(held.columns.len(), |at| at + usize::from(after));
            held.columns.insert(at, column.clone());
        });
        Some(id)
    }

    fn rename_column(
        &mut self,
        project: PathBuf,
        board: String,
        column: String,
        name: String,
    ) -> bool {
        let Some((s, held)) = self.at(&project, &board) else {
            return false;
        };
        if held.column(&column).is_none() {
            return false;
        }
        self.write(s, &board, move |held| {
            held.rename_column(&column, &name);
        })
    }

    fn move_column(
        &mut self,
        project: PathBuf,
        board: String,
        column: String,
        before: Option<String>,
    ) -> bool {
        let Some((s, held)) = self.at(&project, &board) else {
            return false;
        };
        if !held.clone().move_column_before(&column, before.as_deref()) {
            return false;
        }
        self.write(s, &board, move |held| {
            held.move_column_before(&column, before.as_deref());
        })
    }

    fn fold_column(
        &mut self,
        project: PathBuf,
        board: String,
        column: String,
        collapsed: bool,
    ) -> bool {
        let Some((s, held)) = self.at(&project, &board) else {
            return false;
        };
        if held.column(&column).is_none() {
            return false;
        }
        self.write(s, &board, move |held| {
            if let Some(at) = held.columns.iter_mut().find(|at| at.id == column) {
                at.collapsed = collapsed;
            }
        })
    }

    fn remove_column(&mut self, project: PathBuf, board: String, column: String) -> bool {
        let Some((s, held)) = self.at(&project, &board) else {
            return false;
        };
        if !held.clone().remove_column(&column) {
            return false;
        }
        self.write(s, &board, move |held| {
            held.remove_column(&column);
        })
    }

    fn add_card(
        &mut self,
        project: PathBuf,
        board: String,
        column: String,
        text: String,
        head: bool,
        session: Option<String>,
    ) -> Option<String> {
        let (s, held) = self.at(&project, &board)?;
        let mut probe = held.clone();
        let mut card: Card = match head {
            true => probe.prepend_card(&column, text),
            false => probe.add_card(&column, text),
        }?
        .clone();
        card.session = session;
        let id = card.id.clone();
        self.write(s, &board, move |held| {
            put(held, &column, card.clone(), head)
        });
        Some(id)
    }

    fn rewrite_card(
        &mut self,
        project: PathBuf,
        board: String,
        card: String,
        text: String,
    ) -> bool {
        let Some((s, held)) = self.at(&project, &board) else {
            return false;
        };
        if held.card(&card).is_none() {
            return false;
        }
        self.write(s, &board, move |held| {
            held.rewrite_card(&card, &text);
        })
    }

    fn rewrite_page(
        &mut self,
        project: PathBuf,
        board: String,
        page: Page,
        base: String,
        text: String,
    ) -> Result<(), String> {
        let Some((s, held)) = self.at(&project, &board) else {
            return Err("The board could not be read.".to_owned());
        };
        draft(&mut held.clone(), &page, &base, &text)?;
        self.write(s, &board, move |held| {
            let _ = draft(held, &page, &base, &text);
        });
        Ok(())
    }

    fn set_busy(
        &mut self,
        project: PathBuf,
        board: String,
        card: String,
        busy: bool,
        session: Option<String>,
    ) -> bool {
        let Some((s, held)) = self.at(&project, &board) else {
            return false;
        };
        if held.card(&card).is_none() {
            return false;
        }
        self.write(s, &board, move |held| {
            held.set_card_busy(&card, busy);
            if busy && let Some(session) = &session {
                held.hold_card(&card, session.clone());
            }
        })
    }

    fn hold(&mut self, project: PathBuf, board: String, card: String, session: String) -> bool {
        let Some((s, held)) = self.at(&project, &board) else {
            return false;
        };
        if held.card(&card).is_none() {
            return false;
        }
        self.write(s, &board, move |held| {
            held.hold_card(&card, session.clone());
        })
    }

    fn move_card(
        &mut self,
        project: PathBuf,
        board: String,
        card: String,
        column: String,
        before: Option<String>,
    ) -> bool {
        let Some((s, held)) = self.at(&project, &board) else {
            return false;
        };
        if !held
            .clone()
            .move_card_before(&card, &column, before.as_deref())
        {
            return false;
        }
        self.write(s, &board, move |held| {
            held.move_card_before(&card, &column, before.as_deref());
        })
    }

    fn carry_card(
        &mut self,
        project: PathBuf,
        board: String,
        card: String,
        to_project: PathBuf,
        to_board: String,
        column: Option<String>,
    ) -> Result<Carried, String> {
        let (from, source) = self
            .at(&project, &board)
            .map(|(s, held)| (s, held.clone()))
            .ok_or_else(|| format!("no board {board} in this project"))?;
        let (to, landing) = self
            .at(&to_project, &to_board)
            .map(|(s, held)| (s, held.clone()))
            .ok_or_else(|| format!("no board {to_board} in {}", to_project.display()))?;
        if from == to && board == to_board {
            return Err(format!("{card} is on that board already"));
        }
        let ends = self.card_ends(from, &board, &card);
        let (mut source, mut landing) = (source, landing);
        let landed = board::carry_card(&mut source, &mut landing, &card, column.as_deref())
            .ok_or_else(|| format!("{card} has nowhere to land on {}", landing.label()))?;
        let lane = landing
            .column_of(&landed.id)
            .map(|lane| lane.id.clone())
            .unwrap_or_default();
        let carried = landing.card(&landed.id).cloned().expect("just landed");
        self.disk.carry_files(
            self.shelves[from].store.clone(),
            (board.clone(), card.clone()),
            self.shelves[to].store.clone(),
            (to_board.clone(), landed.id.clone()),
        );
        {
            let card = carried.clone();
            self.write(to, &to_board, move |held| {
                put(held, &lane, card.clone(), false)
            });
        }
        let gone = card.clone();
        self.write(from, &board, move |held| {
            held.remove_card(&gone);
        });
        if let Some((place, others)) = ends
            && let Some(handle) = carried.handle
        {
            let at = Place {
                project: self.shelves[to].path.clone(),
                key: landing.key.clone(),
                handle,
            };
            let edits = blocking::moved(&place, &at, &to_board, &landed.id, &others);
            self.write_edits(edits);
        }
        Ok(landed)
    }

    fn remove_card(&mut self, project: PathBuf, board: String, card: String) -> bool {
        let Some((s, held)) = self.at(&project, &board) else {
            return false;
        };
        if held.card(&card).is_none() {
            return false;
        }
        let edits = self
            .card_ends(s, &board, &card)
            .map(|(place, others)| blocking::forget(&place, &others))
            .unwrap_or_default();
        self.write(s, &board, move |held| {
            held.remove_card(&card);
        });
        self.write_edits(edits);
        true
    }

    fn set_blockers(
        &mut self,
        project: PathBuf,
        board: String,
        card: String,
        blockers: Vec<String>,
    ) -> Result<Vec<String>, String> {
        let Some((s, held)) = self.at(&project, &board).map(|(s, held)| (s, held.clone())) else {
            return Err(format!("no board {board} in this project"));
        };
        let Some(waiter) = held.card(&card) else {
            return Err(format!("no card {card} on {}", held.label()));
        };
        let had = waiter.blocked_by.clone();
        let place = Place::of(&self.shelves[s].path, &held, waiter)
            .ok_or_else(|| format!("{card} has no handle to be named by"))?;
        let edits = blocking::set_blockers(&*self, &place, &board, &card, &had, &blockers)?;
        let written = edits
            .iter()
            .find_map(|edit| match &edit.change {
                blocking::Change::Waits(list) if edit.card == card => Some(list.clone()),
                _ => None,
            })
            .unwrap_or_default();
        self.write_edits(edits);
        Ok(written)
    }

    fn reload(&mut self, project: PathBuf, boards: Option<Vec<String>>) {
        let Some(s) = self.find(&project) else {
            return;
        };
        let shelf = &self.shelves[s];
        self.disk.read(
            shelf.store.clone(),
            shelf.path.clone(),
            boards.map(|ids| ids.into_iter().collect()),
            shelf.seq,
        );
    }

    fn snapshot(&mut self) -> Vec<Listed> {
        self.land();
        self.shelves
            .iter()
            .filter(|shelf| shelf.open)
            .map(Shelf::listed)
            .collect()
    }
}

/// Put `card` into `column` of `board`, at its head or its end, where the
/// board does not hold it yet. A handle another card holds is given the next
/// one free.
fn put(board: &mut Board, column: &str, mut card: Card, head: bool) {
    if board.card(&card.id).is_some() {
        return;
    }
    if let Some(handle) = card.handle
        && board.card_at(handle).is_some()
    {
        card.handle = Some(board.next_handle.max(board::FIRST));
    }
    let Some(at) = board.columns.iter_mut().find(|at| at.id == column) else {
        return;
    };
    let handle = card.handle;
    match head {
        true => at.cards.insert(0, card),
        false => at.cards.push(card),
    }
    if let Some(handle) = handle {
        board.next_handle = board.next_handle.max(handle + 1);
    }
}

/// Give `page` of `board` exactly `text`, where what it says now is `base` or
/// `text`.
fn draft(board: &mut Board, page: &Page, base: &str, text: &str) -> Result<(), String> {
    let held = board
        .page_text(page)
        .ok_or("The card was removed or moved. Your draft is retained.")?;
    if matches!(page, Page::Card(_)) && text.trim().is_empty() {
        return Err("A card needs some text. Use the card menu to delete it.".into());
    }
    if held != base && held != text {
        return Err(match page {
            Page::Card(_) => "The card changed while you were editing. Copy your draft before cancelling to reload it.",
            Page::Description => "The description changed while you were editing. Copy your draft before cancelling to reload it.",
        }
        .into());
    }
    board.rewrite_page(page, text);
    Ok(())
}

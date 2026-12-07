//! The boards of the projects the runtime holds, and every write to them:
//! `protocol::boards`, answered by [`Boards`] over [`Shelves`].

use crate::shelves::{Kept, Note, Shelves, disk::Disk};
use artifact::{
    board::{
        self, Board, Card, Landed as Carried, Page, View,
        blocking::{self, Counterpart, Edit, Found, Place},
        key,
    },
    error::{Act, Error},
    label,
    project::{Project as _, fs},
    reference,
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

/// The boards of every project the runtime holds, and what their calls
/// changed since the last take.
pub struct Boards(pub(crate) Shelves<Board>);

impl Kept for Board {
    fn id(&self) -> &str {
        &self.id
    }

    fn rebase(&mut self, base: &Self) {
        self.take_versions(base);
    }

    fn touched(&self) -> u128 {
        self.touched
    }

    fn touch(&mut self, at: u128) {
        self.touched = at;
    }

    fn labels(&self) -> &[String] {
        &self.labels
    }

    fn labels_mut(&mut self) -> &mut Vec<String> {
        &mut self.labels
    }

    fn seal(&mut self) {
        Board::seal(self);
    }

    fn holds_the_same(&self, other: &Self) -> bool {
        Board::holds_the_same(self, other)
    }

    fn read(store: &fs::Project, id: &str) -> Option<Self> {
        store.board(id)
    }

    fn read_all(store: &fs::Project) -> Vec<Self> {
        store.boards()
    }

    fn save(store: &fs::Project, record: &mut Self) -> Result<(), Error> {
        store.save_board(record)
    }

    fn remove(store: &fs::Project, id: &str) -> Result<(), Error> {
        store.remove_board(id)
    }
}

impl Boards {
    pub(crate) fn new(disk: Disk<Board>) -> Self {
        Self(Shelves::new(disk))
    }

    pub(crate) fn open(&mut self, path: &Path, store: fs::Project) {
        self.0.open(path, store);
    }

    pub(crate) fn close(&mut self, path: &Path) {
        self.0.close(path);
    }

    /// Let the boards of every project not open go, to be read again off
    /// disk when next named.
    pub fn forget_closed(&mut self) {
        self.0.forget_closed();
    }

    /// Whether events wait for a take.
    pub fn changed(&self) -> bool {
        self.0.changed()
    }

    pub(crate) fn land(&mut self) {
        self.0.land();
    }

    pub(crate) fn relabel(&mut self, relabel: &Relabel) {
        self.0.relabel(relabel);
    }

    /// The events made since the last take, in the order they were made.
    pub(crate) fn take_events(&mut self) -> Vec<Event> {
        self.0
            .take_notes()
            .into_iter()
            .filter_map(|note| match note {
                Note::Listed(project, boards) => Some(Event::Listed(Listed {
                    project,
                    boards: boards.iter().map(Held::from).collect(),
                })),
                Note::Changed(project, board) => Some(Event::Changed {
                    project,
                    board: Held::from(&board),
                }),
                Note::Read(project, board) => Some(Event::Read {
                    project,
                    board: Held::from(&board),
                }),
                Note::Refused(project, board) => Some(Event::Refused {
                    project,
                    board: Held::from(&board),
                }),
                Note::Removed(project, board) => Some(Event::Removed { project, board }),
                Note::Made(..) => None,
            })
            .collect()
    }

    /// Board `id` of the project at `path`.
    fn at(&mut self, path: &Path, id: &str) -> Option<&Board> {
        self.0.get(path, id)
    }

    /// The project at `path` as its shelf names it.
    fn home(&self, path: &Path) -> PathBuf {
        self.0
            .held(path)
            .map_or_else(|| path.to_path_buf(), |(home, _)| home.to_path_buf())
    }

    /// Change board `id` of the project at `path` with `edit`, and save it
    /// where that changed it. Says whether the project holds the board.
    fn write(
        &mut self,
        path: &Path,
        id: &str,
        edit: impl Fn(&mut Board) + Send + Sync + 'static,
    ) -> bool {
        self.0
            .write(path, id, true, move |board| {
                edit(board);
                true
            })
            .is_some()
    }

    /// Lay `edits` on the boards they land on.
    fn write_edits(&mut self, edits: Vec<Edit>) {
        let edits = Arc::new(edits);
        for (path, id) in blocking::boards(&edits) {
            if self.0.held(&path).is_none() {
                continue;
            }
            let edits = edits.clone();
            let at = path.clone();
            self.write(&at, &id, move |board| {
                blocking::apply(&edits, &path, board);
            });
        }
    }

    /// Where card `card` of board `board` of the project at `path` is, and
    /// the cards its lists name.
    fn card_ends(&self, path: &Path, board: &str, card: &str) -> Option<(Place, Vec<Counterpart>)> {
        let (home, mut boards) = self.0.held(path)?;
        let board = boards.find(|held| held.id == board)?;
        let card = board.card(card)?;
        let place = Place::of(home, board, card)?;
        let others = blocking::counterparts(self, home, card);
        Some((place, others))
    }

    /// [`Self::card_ends`] for every card of board `board`, with each card's
    /// id.
    fn board_ends(&self, path: &Path, board: &str) -> Vec<(Place, String, Vec<Counterpart>)> {
        let Some(held) = self
            .0
            .held(path)
            .and_then(|(_, mut boards)| boards.find(|held| held.id == board))
        else {
            return Vec::new();
        };
        held.columns
            .iter()
            .flat_map(|column| &column.cards)
            .filter_map(|card| {
                let (place, others) = self.card_ends(path, board, &card.id)?;
                Some((place, card.id.clone(), others))
            })
            .collect()
    }
}

impl blocking::Shelf for Boards {
    fn project(&self, from: &Path, name: Option<&str>) -> Option<PathBuf> {
        let Some(name) = name else {
            return Some(from.to_path_buf());
        };
        let mut named = self.0.opened().filter(|path| reference::names(path, name));
        match (named.next(), named.next()) {
            (Some(one), None) => Some(one.to_path_buf()),
            _ => None,
        }
    }

    fn card(&self, project: &Path, key: &str, handle: u64) -> Option<Found> {
        let (_, mut boards) = self.0.held(project)?;
        let board = boards.find(|board| board.keyed(key))?;
        Some(Found {
            board: board.id.clone(),
            key: board.key.clone(),
            card: board.card_at(handle)?.id.clone(),
        })
    }
}

impl Handler for Boards {
    fn list(&mut self, project: PathBuf) -> Result<Vec<Held>, String> {
        Ok(self.0.list(&project)?.iter().map(Held::from).collect())
    }

    fn create(
        &mut self,
        project: PathBuf,
        name: String,
        key: String,
        view: View,
    ) -> Result<Held, String> {
        let key = key::claim(&key, &self.0.list(&project)?, None).map_err(|e| e.to_string())?;
        let board = self
            .0
            .store(&project)?
            .create_board(name.trim(), &key, view)
            .map_err(|e| Error::failed("the board", Act::Written, e).to_string())?;
        let held = Held::from(&board);
        self.0.add(&project, board)?;
        Ok(held)
    }

    fn rename(
        &mut self,
        project: PathBuf,
        board: String,
        name: String,
        key: Option<String>,
    ) -> Result<(), String> {
        let Some(held) = self.at(&project, &board) else {
            return Err(format!("no board {board} in this project"));
        };
        let was = held.key.clone();
        let key = match key {
            Some(key) => key::claim(&key, &self.0.list(&project)?, Some(&board))
                .map_err(|e| e.to_string())?,
            None => was.clone(),
        };
        // Found under the old key: every card naming one of this board's
        // cards names it again under the new one.
        let ends = match key != was {
            true => self.board_ends(&project, &board),
            false => Vec::new(),
        };
        let name = name.trim().to_owned();
        let keyed = key.clone();
        self.write(&project, &board, move |held| {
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
        self.write(&project, &board, move |held| {
            held.description = description.clone()
        })
    }

    fn label(&mut self, project: PathBuf, board: String, labels: Vec<String>) -> bool {
        let labels = label::normalize_all(labels);
        self.write(&project, &board, move |held| held.labels = labels.clone())
    }

    fn archive(&mut self, project: PathBuf, board: String, archived: bool) -> bool {
        self.write(&project, &board, move |held| held.archived = archived)
    }

    fn set_view(&mut self, project: PathBuf, board: String, view: View) -> bool {
        self.write(&project, &board, move |held| held.view = view)
    }

    fn remove(&mut self, project: PathBuf, board: String) -> bool {
        if self.at(&project, &board).is_none() {
            return false;
        }
        let edits = self
            .board_ends(&project, &board)
            .into_iter()
            .flat_map(|(place, _, others)| blocking::forget(&place, &others))
            .collect();
        self.0.remove(&project, &board);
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
        let mut probe = self.at(&project, &board)?.clone();
        let column = match &beside {
            Some(beside) => probe.add_column_beside(&name, beside, after)?.clone(),
            None => probe.add_column(&name).clone(),
        };
        let id = column.id.clone();
        self.write(&project, &board, move |held| {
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
        let Some(held) = self.at(&project, &board) else {
            return false;
        };
        if held.column(&column).is_none() {
            return false;
        }
        self.write(&project, &board, move |held| {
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
        let Some(held) = self.at(&project, &board) else {
            return false;
        };
        if !held.clone().move_column_before(&column, before.as_deref()) {
            return false;
        }
        self.write(&project, &board, move |held| {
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
        let Some(held) = self.at(&project, &board) else {
            return false;
        };
        if held.column(&column).is_none() {
            return false;
        }
        self.write(&project, &board, move |held| {
            if let Some(at) = held.columns.iter_mut().find(|at| at.id == column) {
                at.collapsed = collapsed;
            }
        })
    }

    fn remove_column(&mut self, project: PathBuf, board: String, column: String) -> bool {
        let Some(held) = self.at(&project, &board) else {
            return false;
        };
        if !held.clone().remove_column(&column) {
            return false;
        }
        self.write(&project, &board, move |held| {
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
        let mut probe = self.at(&project, &board)?.clone();
        let mut card: Card = match head {
            true => probe.prepend_card(&column, text),
            false => probe.add_card(&column, text),
        }?
        .clone();
        card.session = session;
        let id = card.id.clone();
        self.write(&project, &board, move |held| {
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
        let Some(held) = self.at(&project, &board) else {
            return false;
        };
        if held.card(&card).is_none() {
            return false;
        }
        self.write(&project, &board, move |held| {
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
        let Some(held) = self.at(&project, &board) else {
            return Err("The board could not be read.".to_owned());
        };
        draft(&mut held.clone(), &page, &base, &text)?;
        self.0.write(&project, &board, true, move |held| {
            draft(held, &page, &base, &text).is_ok()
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
        let Some(held) = self.at(&project, &board) else {
            return false;
        };
        if held.card(&card).is_none() {
            return false;
        }
        self.write(&project, &board, move |held| {
            held.set_card_busy(&card, busy);
            if busy && let Some(session) = &session {
                held.hold_card(&card, session.clone());
            }
        })
    }

    fn hold(&mut self, project: PathBuf, board: String, card: String, session: String) -> bool {
        let Some(held) = self.at(&project, &board) else {
            return false;
        };
        if held.card(&card).is_none() {
            return false;
        }
        self.write(&project, &board, move |held| {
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
        let Some(held) = self.at(&project, &board) else {
            return false;
        };
        if !held
            .clone()
            .move_card_before(&card, &column, before.as_deref())
        {
            return false;
        }
        self.write(&project, &board, move |held| {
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
        let source = self
            .at(&project, &board)
            .cloned()
            .ok_or_else(|| format!("no board {board} in this project"))?;
        let landing = self
            .at(&to_project, &to_board)
            .cloned()
            .ok_or_else(|| format!("no board {to_board} in {}", to_project.display()))?;
        let home = self.home(&to_project);
        if self.home(&project) == home && board == to_board {
            return Err(format!("{card} is on that board already"));
        }
        let ends = self.card_ends(&project, &board, &card);
        let (mut source, mut landing) = (source, landing);
        let landed = board::carry_card(&mut source, &mut landing, &card, column.as_deref())
            .ok_or_else(|| format!("{card} has nowhere to land on {}", landing.label()))?;
        let lane = landing
            .column_of(&landed.id)
            .map(|lane| lane.id.clone())
            .unwrap_or_default();
        let carried = landing.card(&landed.id).cloned().expect("just landed");
        let (store, to) = (self.0.store(&project)?, self.0.store(&to_project)?);
        {
            let (board, card) = (board.clone(), card.clone());
            let (to_board, to_card) = (to_board.clone(), landed.id.clone());
            self.0.after(move || {
                let _ = store.carry_card_files(&board, &card, &to, &to_board, &to_card);
            });
        }
        {
            let card = carried.clone();
            self.write(&to_project, &to_board, move |held| {
                put(held, &lane, card.clone(), false)
            });
        }
        let gone = card.clone();
        self.write(&project, &board, move |held| {
            held.remove_card(&gone);
        });
        if let Some((place, others)) = ends
            && let Some(handle) = carried.handle
        {
            let at = Place {
                project: home,
                key: landing.key.clone(),
                handle,
            };
            let edits = blocking::moved(&place, &at, &to_board, &landed.id, &others);
            self.write_edits(edits);
        }
        Ok(landed)
    }

    fn remove_card(&mut self, project: PathBuf, board: String, card: String) -> bool {
        let Some(held) = self.at(&project, &board) else {
            return false;
        };
        if held.card(&card).is_none() {
            return false;
        }
        let edits = self
            .card_ends(&project, &board, &card)
            .map(|(place, others)| blocking::forget(&place, &others))
            .unwrap_or_default();
        self.write(&project, &board, move |held| {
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
        let Some(held) = self.at(&project, &board).cloned() else {
            return Err(format!("no board {board} in this project"));
        };
        let Some(waiter) = held.card(&card) else {
            return Err(format!("no card {card} on {}", held.label()));
        };
        let had = waiter.blocked_by.clone();
        let place = Place::of(&self.home(&project), &held, waiter)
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
        let ids: Option<BTreeSet<String>> = boards.map(|ids| ids.into_iter().collect());
        self.0.reload(
            &project,
            Box::new(move |store| {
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
                match named {
                    Some(named) if !unsettled => (ids, named),
                    _ => (None, store.boards()),
                }
            }),
        );
    }

    fn snapshot(&mut self) -> Vec<Listed> {
        self.0
            .snapshot()
            .into_iter()
            .map(|(project, boards)| Listed {
                project,
                boards: boards.iter().map(Held::from).collect(),
            })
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

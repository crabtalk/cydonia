//! The boards a project holds, and the columns and cards on them. Every write
//! is a `protocol::boards` call on the runtime; the boards change on the
//! events it makes.
//!
//! A continuation of [`Workspace`]'s one `impl`, which is why it opens on
//! `use super::*`: these methods work on the same struct and reach the same
//! names as the rest of it.
use super::*;
use crate::model::{project::HeldBoard, workspace::Entry};
use artifact::{
    board::{self, key},
    kind::Kind,
};
use bezel::gpui::Entity;
use protocol::{board::Event, boards::Handler as _};
use runtime::boards::Boards;
use std::collections::{HashMap, HashSet};

impl Workspace {
    /// Make a `boards` call on the runtime, then apply the events it, and
    /// every call before it, made. Taking board `id` out of preview, where it
    /// names one.
    fn run_boards<T>(
        &mut self,
        id: Option<&str>,
        cx: &mut Context<Self>,
        f: impl FnOnce(&mut Boards) -> T,
    ) -> T {
        if let Some(id) = id {
            self.keep_edited(Kind::Board, id);
        }
        self.run_projects(cx, |runtime| f(&mut runtime.boards()))
    }

    /// Apply a `boards` event to the project it is about.
    pub(super) fn apply_board(&mut self, event: Event, cx: &mut Context<Self>) {
        let path = match &event {
            Event::Listed(shelf) => &shelf.project,
            Event::Changed { project, .. }
            | Event::Read { project, .. }
            | Event::Refused { project, .. }
            | Event::Removed { project, .. } => project,
        };
        let id = self.ids.intern(path);
        let Some(ix) = self.project_ix(id) else {
            return;
        };
        let refused = matches!(event, Event::Refused { .. });
        let open = &mut self.projects[ix];
        match event {
            Event::Listed(shelf) => {
                let selected = open
                    .board
                    .and_then(|ix| open.boards.get(ix))
                    .map(|held| held.id.clone());
                let mut held: HashMap<String, HeldBoard> = open
                    .boards
                    .drain(..)
                    .map(|held| (held.id.clone(), held))
                    .collect();
                let mut moved = false;
                open.boards = shelf
                    .boards
                    .into_iter()
                    .map(|fresh| {
                        let fresh = Board::from(fresh);
                        match held.remove(&fresh.id) {
                            Some(kept) => {
                                kept.board.update(cx, |board, cx| {
                                    if board.adopt(fresh) {
                                        moved = true;
                                        cx.notify();
                                    }
                                });
                                kept
                            }
                            None => HeldBoard::new(fresh, cx),
                        }
                    })
                    .collect();
                open.board = selected.and_then(|id| open.board_ix(&id));
                if moved {
                    cx.emit(Reloaded);
                }
                cx.notify();
            }
            Event::Changed { board, .. } => {
                let fresh = Board::from(board);
                match open.board_ix(&fresh.id) {
                    Some(at) => {
                        let listed = open.boards[at].board.update(cx, |held, cx| {
                            let listed = held.name != fresh.name
                                || held.key != fresh.key
                                || held.archived != fresh.archived
                                || held.labels != fresh.labels;
                            *held = fresh;
                            cx.notify();
                            listed
                        });
                        if listed {
                            cx.notify();
                        }
                    }
                    None => {
                        open.boards.insert(0, HeldBoard::new(fresh, cx));
                        open.board = open.board.map(|at| at + 1);
                        cx.notify();
                    }
                }
            }
            Event::Read { board, .. } | Event::Refused { board, .. } => {
                if refused {
                    cx.emit(BoardRefused {
                        project: id,
                        board: board.board.id.clone(),
                    });
                }
                let fresh = Board::from(board);
                if let Some(at) = open.board_ix(&fresh.id) {
                    open.boards[at].board.update(cx, |held, cx| {
                        *held = fresh;
                        cx.notify();
                    });
                    cx.emit(Reloaded);
                    cx.notify();
                }
            }
            Event::Removed { board, .. } => {
                let Some(at) = open.board_ix(&board) else {
                    return;
                };
                open.boards.remove(at);
                open.board = open
                    .board
                    .filter(|open| *open != at)
                    .map(|open| if open > at { open - 1 } else { open });
                cx.notify();
            }
        }
    }

    /// The directory of the open project holding board `id`.
    fn board_home(&self, id: &str) -> Option<PathBuf> {
        self.projects
            .iter()
            .find(|open| open.board_ix(id).is_some())
            .map(|open| open.path.clone())
    }

    /// Save a draft of `page`, where what it says now is `base` or the draft.
    pub fn save_page_draft(
        &mut self,
        member: &Entry,
        page: &board::Page,
        base: &str,
        text: &str,
        cx: &mut Context<Self>,
    ) -> Result<(), String> {
        let path = self
            .project(member.project)
            .map(|open| open.path.clone())
            .ok_or("The project is no longer open.")?;
        let (page, base, text) = (page.clone(), base.to_owned(), text.to_owned());
        self.run_boards(Some(&member.id), cx, |boards| {
            boards.rewrite_page(path, member.id.clone(), page, base, text)
        })
    }

    /// The key a board called `name` would take in `project`, clear of the
    /// keys its boards hold. A blank name is keyed as [`board::NAMED`].
    pub fn free_key(&self, project: usize, name: &str, cx: &App) -> String {
        let taken: HashSet<String> = self
            .projects
            .get(project)
            .map(|open| {
                open.boards
                    .iter()
                    .map(|held| held.board.read(cx).key.clone())
                    .collect()
            })
            .unwrap_or_default();
        let name = match name.trim() {
            "" => board::NAMED,
            typed => typed,
        };
        key::derive(name, &taken)
    }

    /// A board in `project`, called and keyed as the dialog that asked for it
    /// has them, and opened as it lands. Answers what is wrong rather than
    /// making the board anyway.
    pub fn new_board(
        &mut self,
        project: usize,
        name: String,
        key: &str,
        cx: &mut Context<Self>,
    ) -> Result<usize, String> {
        if !self.settings.features.boards {
            return Err("Boards are switched off.".to_owned());
        }
        let view = self.board_view;
        let path = self
            .projects
            .get(project)
            .map(|open| open.path.clone())
            .ok_or("That project is not open.".to_owned())?;
        let key = key.to_owned();
        let made = self.run_boards(None, cx, |boards| boards.create(path, name, key, view))?;
        let ix = self
            .projects
            .get(project)
            .and_then(|open| open.board_ix(&made.board.id))
            .ok_or("The board could not be read.")?;
        self.open_board(project, ix, cx);
        Ok(ix)
    }

    /// Every project's boards are on show, so picking one brings its project
    /// forward with it.
    pub fn open_board(&mut self, project: usize, ix: usize, cx: &mut Context<Self>) {
        let Some(open) = self.projects.get_mut(project) else {
            return;
        };
        if ix >= open.boards.len() {
            return;
        }
        open.board = Some(ix);
        let id = open.boards[ix].id.clone();
        self.active = Some(project);
        self.remember(project, Kind::Board, id, cx);
        cx.notify();
    }

    /// Delete the board listed at `ix` in `project`, and its cards.
    pub fn delete_board(&mut self, project: usize, ix: usize, cx: &mut Context<Self>) {
        let Some((path, id)) = self
            .projects
            .get(project)
            .and_then(|open| Some((open.path.clone(), open.boards.get(ix)?.id.clone())))
        else {
            return;
        };
        self.run_boards(Some(&id), cx, |boards| boards.remove(path, id.clone()));
        cx.notify();
    }

    /// Name and key the board, as the header's panel gives them. Re-keying
    /// renames every handle on the board: `ROAD-12` becomes `BACK-12`.
    pub fn edit_board(
        &mut self,
        id: &str,
        name: String,
        key: &str,
        cx: &mut Context<Self>,
    ) -> Result<(), String> {
        let Some(path) = self.board_home(id) else {
            return Ok(());
        };
        let (board, key) = (id.to_owned(), key.to_owned());
        self.run_boards(Some(id), cx, |boards| {
            boards.rename(path, board, name, Some(key))
        })?;
        self.prune_archived(cx);
        cx.notify();
        Ok(())
    }

    /// Lay one board out the other way — see [`artifact::board::View`].
    pub fn set_board_view(
        &mut self,
        id: &str,
        view: artifact::board::View,
        cx: &mut Context<Self>,
    ) {
        if let Some(path) = self.board_home(id) {
            let board = id.to_owned();
            self.run_boards(Some(id), cx, |boards| boards.set_view(path, board, view));
        }
    }

    pub fn archive_board(&mut self, id: &str, archived: bool, cx: &mut Context<Self>) {
        if let Some(path) = self.board_home(id) {
            let board = id.to_owned();
            self.run_boards(Some(id), cx, |boards| boards.archive(path, board, archived));
        }
        self.prune_archived(cx);
        cx.notify();
    }

    /// The board the board pane would show. Nothing while boards are
    /// switched off.
    pub fn active_board<'a>(&self, cx: &'a App) -> Option<&'a Board> {
        if !self.settings.features.boards {
            return None;
        }
        let project = self.active_project()?;
        project.board(project.board?, cx)
    }

    /// The board `id`, wherever it is open.
    pub fn board_at<'a>(&self, id: &str, cx: &'a App) -> Option<&'a Board> {
        Some(self.board_entity(id)?.read(cx))
    }

    /// The board `id`, as the entity every view drawing it observes.
    pub fn board_entity(&self, id: &str) -> Option<&Entity<Board>> {
        self.projects
            .iter()
            .flat_map(|open| open.boards.iter())
            .find(|held| held.id == id)
            .map(|held| &held.board)
    }

    /// A lane at the end of one board; answers its id.
    pub fn new_column(&mut self, board: &str, cx: &mut Context<Self>) -> Option<String> {
        self.add_column(board, None, false, cx)
    }

    /// A lane beside the one named, on the side given — `after` for the lane
    /// that follows it in the board's own order of its columns.
    pub fn new_column_beside(
        &mut self,
        board: &str,
        id: &str,
        after: bool,
        cx: &mut Context<Self>,
    ) -> Option<String> {
        self.add_column(board, Some(id.to_owned()), after, cx)
    }

    fn add_column(
        &mut self,
        board: &str,
        beside: Option<String>,
        after: bool,
        cx: &mut Context<Self>,
    ) -> Option<String> {
        let path = self.board_home(board)?;
        let id = board.to_owned();
        self.run_boards(Some(board), cx, |boards| {
            boards.add_column(
                path,
                id,
                artifact::board::column::NAMED.to_owned(),
                beside,
                after,
            )
        })
    }

    pub fn rename_column(&mut self, board: &str, id: &str, name: String, cx: &mut Context<Self>) {
        if let Some(path) = self.board_home(board) {
            let (board_id, column) = (board.to_owned(), id.to_owned());
            let name = name.trim().to_owned();
            self.run_boards(Some(board), cx, |boards| {
                boards.rename_column(path, board_id, column, name)
            });
        }
    }

    /// Step a lane one place along, by the lane it lands in front of. A lane
    /// at the end it is stepped past stays.
    pub fn move_column(&mut self, board: &str, id: &str, step: isize, cx: &mut Context<Self>) {
        let Some(held) = self.board_at(board, cx) else {
            return;
        };
        let Some(at) = held.columns.iter().position(|column| column.id == id) else {
            return;
        };
        let to = match at.checked_add_signed(step) {
            Some(to) if to < held.columns.len() => to,
            _ => return,
        };
        // The lane it lands in front of, read after the step: moving right
        // means going in front of the one after the neighbour it swaps with.
        let before = match step > 0 {
            true => held.columns.get(to + 1).map(|column| column.id.clone()),
            false => held.columns.get(to).map(|column| column.id.clone()),
        };
        self.move_column_before(board, id, before.as_deref(), cx);
    }

    /// Put a lane in front of `before`, or at the end for `None`.
    pub fn move_column_before(
        &mut self,
        board: &str,
        id: &str,
        before: Option<&str>,
        cx: &mut Context<Self>,
    ) {
        if let Some(path) = self.board_home(board) {
            let (board_id, column) = (board.to_owned(), id.to_owned());
            let before = before.map(str::to_owned);
            self.run_boards(Some(board), cx, |boards| {
                boards.move_column(path, board_id, column, before)
            });
        }
    }

    /// Fold a lane shut in the list view, or open it back up.
    pub fn toggle_column_collapsed(&mut self, board: &str, id: &str, cx: &mut Context<Self>) {
        let Some(collapsed) = self
            .board_at(board, cx)
            .and_then(|held| held.column(id))
            .map(|column| !column.collapsed)
        else {
            return;
        };
        if let Some(path) = self.board_home(board) {
            let (board_id, column) = (board.to_owned(), id.to_owned());
            self.run_boards(Some(board), cx, |boards| {
                boards.fold_column(path, board_id, column, collapsed)
            });
        }
    }

    /// Drop a lane, which a board refuses while it still holds cards.
    pub fn remove_column(&mut self, board: &str, id: &str, cx: &mut Context<Self>) {
        if let Some(path) = self.board_home(board) {
            let (board_id, column) = (board.to_owned(), id.to_owned());
            self.run_boards(Some(board), cx, |boards| {
                boards.remove_column(path, board_id, column)
            });
        }
    }

    /// A card at the end of a lane, or at its head; answers its id.
    pub fn add_card(
        &mut self,
        board: &str,
        column: &str,
        text: String,
        head: bool,
        cx: &mut Context<Self>,
    ) -> Option<String> {
        let path = self.board_home(board)?;
        let (board_id, column) = (board.to_owned(), column.to_owned());
        self.run_boards(Some(board), cx, |boards| {
            boards.add_card(path, board_id, column, text, head, None)
        })
    }

    pub fn rewrite_card(&mut self, board: &str, card: &str, text: String, cx: &mut Context<Self>) {
        if let Some(path) = self.board_home(board) {
            let (board_id, card) = (board.to_owned(), card.to_owned());
            self.run_boards(Some(board), cx, |boards| {
                boards.rewrite_card(path, board_id, card, text)
            });
        }
    }

    /// Record the session filed under `record` as the one that last held each
    /// of `cards`.
    pub fn hold_cards(
        &mut self,
        board: &str,
        cards: &[String],
        record: &str,
        cx: &mut Context<Self>,
    ) {
        let Some(path) = self.board_home(board) else {
            return;
        };
        self.run_boards(Some(board), cx, |boards| {
            for card in cards {
                boards.hold(
                    path.clone(),
                    board.to_owned(),
                    card.clone(),
                    record.to_owned(),
                );
            }
        });
    }

    /// Move a card between the lanes of the board listed at `ix` in
    /// `project`, in front of `before` or at the end.
    pub fn move_card_within(
        &mut self,
        (project, ix): (usize, usize),
        card: &str,
        column: &str,
        before: Option<&str>,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some((path, id)) = self
            .projects
            .get(project)
            .and_then(|open| Some((open.path.clone(), open.boards.get(ix)?.id.clone())))
        else {
            return false;
        };
        let (card, column, before) = (
            card.to_owned(),
            column.to_owned(),
            before.map(str::to_owned),
        );
        self.run_boards(Some(&id.clone()), cx, |boards| {
            boards.move_card(path, id, card, column, before)
        })
    }

    /// Carry a card to another board, which may be in another project.
    /// Answers what it is called where it landed — `PLAN-3` — and nothing
    /// where it did not move.
    pub fn carry_card(
        &mut self,
        from: (usize, usize),
        to: (usize, usize),
        card: &str,
        column: Option<&str>,
        cx: &mut Context<Self>,
    ) -> Option<String> {
        if from == to {
            return None;
        }
        let at = |(project, ix): (usize, usize)| {
            let open = self.projects.get(project)?;
            Some((open.path.clone(), open.boards.get(ix)?.id.clone()))
        };
        let (path, board) = at(from)?;
        let (to_path, to_board) = at(to)?;
        let (card, column) = (card.to_owned(), column.map(str::to_owned));
        self.run_boards(Some(&board.clone()), cx, |boards| {
            boards.carry_card(path, board, card, to_path, to_board, column)
        })
        .ok()
        .map(|landed| landed.said)
    }

    /// Give card `card` of board `board` exactly `wanted` to wait on, each as
    /// its project writes it. Answers the first of `wanted` that names no
    /// card.
    pub fn set_card_blockers(
        &mut self,
        board: &str,
        card: &str,
        wanted: &[String],
        cx: &mut Context<Self>,
    ) -> Result<(), String> {
        let Some(path) = self.board_home(board) else {
            return Ok(());
        };
        let (board_id, card, wanted) = (board.to_owned(), card.to_owned(), wanted.to_vec());
        self.run_boards(Some(board), cx, |boards| {
            boards.set_blockers(path, board_id, card, wanted)
        })
        .map(drop)
    }

    /// Take card `card` off board `board`, and off the lists of every card
    /// naming it. Says whether it was there.
    pub fn remove_card(&mut self, board: &str, card: &str, cx: &mut Context<Self>) -> bool {
        let Some(path) = self.board_home(board) else {
            return false;
        };
        let (board_id, card) = (board.to_owned(), card.to_owned());
        self.run_boards(Some(board), cx, |boards| {
            boards.remove_card(path, board_id, card)
        })
    }
}

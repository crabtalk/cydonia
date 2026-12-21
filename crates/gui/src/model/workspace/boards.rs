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
use protocol::{board::Event, boards};
use std::collections::{HashMap, HashSet};

impl Workspace {
    /// Make `boards` call `request` on the machine, then apply the events
    /// it, and every call before it, made. Taking board `id` out of preview,
    /// where it names one.
    fn call_boards(
        &mut self,
        machine: Machine,
        id: Option<&str>,
        request: boards::Request,
        cx: &mut Context<Self>,
    ) -> Task<boards::Response> {
        if let Some(id) = id {
            self.keep_edited(Kind::Board, id);
        }
        self.call(machine, request, cx)
    }

    /// Apply a `boards` event to the project it is about.
    pub(super) fn apply_board(&mut self, machine: Machine, event: Event, cx: &mut Context<Self>) {
        let path = match &event {
            Event::Listed(shelf) => &shelf.project,
            Event::Changed { project, .. }
            | Event::Read { project, .. }
            | Event::Refused { project, .. }
            | Event::Removed { project, .. } => project,
        };
        let id = self.ids.intern(machine, path);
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

    /// The machine and directory of the open project holding board `id`.
    fn board_home(&self, id: &str) -> Option<(Machine, PathBuf)> {
        self.projects
            .iter()
            .find(|open| open.board_ix(id).is_some())
            .map(|open| (open.machine, open.path.clone()))
    }

    /// Save a draft of `page`, where what it says now is `base` or the draft.
    pub fn save_page_draft(
        &mut self,
        member: &Entry,
        page: &board::Page,
        base: &str,
        text: &str,
        cx: &mut Context<Self>,
    ) -> Task<Result<(), String>> {
        let Some((machine, project)) = self
            .project(member.project)
            .map(|open| (open.machine, open.path.clone()))
        else {
            return Task::ready(Err("The project is no longer open.".to_owned()));
        };
        let rewrite = boards::Request::rewrite_page {
            project,
            board: member.id.clone(),
            page: page.clone(),
            base: base.to_owned(),
            text: text.to_owned(),
        };
        self.call_boards(machine, Some(&member.id), rewrite, cx)
            .answered(self, cx, |_, answer, _| match answer {
                boards::Response::rewrite_page(written) => written,
                _ => Err("the page was not written".to_owned()),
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
    ) -> Task<Result<usize, String>> {
        if !self.settings.features.boards {
            return Task::ready(Err("Boards are switched off.".to_owned()));
        }
        let Some(open) = self.projects.get(project) else {
            return Task::ready(Err("That project is not open.".to_owned()));
        };
        let (id, machine, create) = (
            open.id,
            open.machine,
            boards::Request::create {
                project: open.path.clone(),
                name,
                key: key.to_owned(),
                view: self.board_view,
            },
        );
        self.call_boards(machine, None, create, cx)
            .answered(self, cx, move |this, made, cx| {
                let made = match made {
                    boards::Response::create(made) => made?,
                    _ => return Err("The board could not be made.".to_owned()),
                };
                let project = this
                    .project_ix(id)
                    .ok_or("That project is not open.".to_owned())?;
                let ix = this.projects[project]
                    .board_ix(&made.board.id)
                    .ok_or("The board could not be read.")?;
                this.open_board(project, ix, cx);
                Ok(ix)
            })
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
        let Some((machine, path, id)) = self.projects.get(project).and_then(|open| {
            Some((
                open.machine,
                open.path.clone(),
                open.boards.get(ix)?.id.clone(),
            ))
        }) else {
            return;
        };
        let remove = boards::Request::remove {
            project: path,
            board: id.clone(),
        };
        self.call_boards(machine, Some(&id), remove, cx).detach();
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
    ) -> Task<Result<(), String>> {
        let Some((machine, project)) = self.board_home(id) else {
            return Task::ready(Ok(()));
        };
        let rename = boards::Request::rename {
            project,
            board: id.to_owned(),
            name,
            key: Some(key.to_owned()),
        };
        self.call_boards(machine, Some(id), rename, cx)
            .answered(self, cx, |this, renamed, cx| {
                match renamed {
                    boards::Response::rename(renamed) => renamed?,
                    _ => return Err("The board could not be renamed.".to_owned()),
                }
                this.prune_archived(cx);
                cx.notify();
                Ok(())
            })
    }

    /// Lay one board out the other way — see [`artifact::board::View`].
    pub fn set_board_view(
        &mut self,
        id: &str,
        view: artifact::board::View,
        cx: &mut Context<Self>,
    ) {
        if let Some((machine, project)) = self.board_home(id) {
            let set = boards::Request::set_view {
                project,
                board: id.to_owned(),
                view,
            };
            self.call_boards(machine, Some(id), set, cx).detach();
        }
    }

    pub fn archive_board(&mut self, id: &str, archived: bool, cx: &mut Context<Self>) {
        if let Some((machine, project)) = self.board_home(id) {
            let archive = boards::Request::archive {
                project,
                board: id.to_owned(),
                archived,
            };
            self.call_boards(machine, Some(id), archive, cx).detach();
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
    pub fn new_column(&mut self, board: &str, cx: &mut Context<Self>) -> Task<Option<String>> {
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
    ) -> Task<Option<String>> {
        self.add_column(board, Some(id.to_owned()), after, cx)
    }

    fn add_column(
        &mut self,
        board: &str,
        beside: Option<String>,
        after: bool,
        cx: &mut Context<Self>,
    ) -> Task<Option<String>> {
        let Some((machine, project)) = self.board_home(board) else {
            return Task::ready(None);
        };
        let add = boards::Request::add_column {
            project,
            board: board.to_owned(),
            name: artifact::board::column::NAMED.to_owned(),
            beside,
            after,
        };
        self.call_boards(machine, Some(board), add, cx).answered(
            self,
            cx,
            |_, added, _| match added {
                boards::Response::add_column(column) => column,
                _ => None,
            },
        )
    }

    pub fn rename_column(&mut self, board: &str, id: &str, name: String, cx: &mut Context<Self>) {
        if let Some((machine, project)) = self.board_home(board) {
            let rename = boards::Request::rename_column {
                project,
                board: board.to_owned(),
                column: id.to_owned(),
                name: name.trim().to_owned(),
            };
            self.call_boards(machine, Some(board), rename, cx).detach();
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
        if let Some((machine, project)) = self.board_home(board) {
            let move_column = boards::Request::move_column {
                project,
                board: board.to_owned(),
                column: id.to_owned(),
                before: before.map(str::to_owned),
            };
            self.call_boards(machine, Some(board), move_column, cx)
                .detach();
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
        if let Some((machine, project)) = self.board_home(board) {
            let fold = boards::Request::fold_column {
                project,
                board: board.to_owned(),
                column: id.to_owned(),
                collapsed,
            };
            self.call_boards(machine, Some(board), fold, cx).detach();
        }
    }

    /// Drop a lane, which a board refuses while it still holds cards.
    pub fn remove_column(&mut self, board: &str, id: &str, cx: &mut Context<Self>) {
        if let Some((machine, project)) = self.board_home(board) {
            let remove = boards::Request::remove_column {
                project,
                board: board.to_owned(),
                column: id.to_owned(),
            };
            self.call_boards(machine, Some(board), remove, cx).detach();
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
    ) -> Task<Option<String>> {
        let Some((machine, project)) = self.board_home(board) else {
            return Task::ready(None);
        };
        let add = boards::Request::add_card {
            project,
            board: board.to_owned(),
            column: column.to_owned(),
            text,
            head,
            session: None,
        };
        self.call_boards(machine, Some(board), add, cx).answered(
            self,
            cx,
            |_, added, _| match added {
                boards::Response::add_card(card) => card,
                _ => None,
            },
        )
    }

    pub fn rewrite_card(&mut self, board: &str, card: &str, text: String, cx: &mut Context<Self>) {
        if let Some((machine, project)) = self.board_home(board) {
            let rewrite = boards::Request::rewrite_card {
                project,
                board: board.to_owned(),
                card: card.to_owned(),
                text,
            };
            self.call_boards(machine, Some(board), rewrite, cx).detach();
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
        let Some((machine, path)) = self.board_home(board) else {
            return;
        };
        for card in cards {
            let hold = boards::Request::hold {
                project: path.clone(),
                board: board.to_owned(),
                card: card.clone(),
                session: record.to_owned(),
            };
            self.call_boards(machine, Some(board), hold, cx).detach();
        }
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
    ) {
        let Some((machine, path, id)) = self.projects.get(project).and_then(|open| {
            Some((
                open.machine,
                open.path.clone(),
                open.boards.get(ix)?.id.clone(),
            ))
        }) else {
            return;
        };
        let move_card = boards::Request::move_card {
            project: path,
            board: id.clone(),
            card: card.to_owned(),
            column: column.to_owned(),
            before: before.map(str::to_owned),
        };
        self.call_boards(machine, Some(&id), move_card, cx).detach();
    }

    /// Carry a card to another board, which may be in another project.
    pub fn carry_card(
        &mut self,
        from: (usize, usize),
        to: (usize, usize),
        card: &str,
        column: Option<&str>,
        cx: &mut Context<Self>,
    ) {
        if from == to {
            return;
        }
        let at = |(project, ix): (usize, usize)| {
            let open = self.projects.get(project)?;
            Some((
                open.machine,
                open.path.clone(),
                open.boards.get(ix)?.id.clone(),
            ))
        };
        let (Some((machine, path, board)), Some((to_machine, to_project, to_board))) =
            (at(from), at(to))
        else {
            return;
        };
        if machine != to_machine {
            return;
        }
        let carry = boards::Request::carry_card {
            project: path,
            board: board.clone(),
            card: card.to_owned(),
            to_project,
            to_board,
            column: column.map(str::to_owned),
        };
        self.call_boards(machine, Some(&board), carry, cx).detach();
    }

    /// Give card `card` of board `board` exactly `wanted` to wait on, each as
    /// its project writes it.
    pub fn set_card_blockers(
        &mut self,
        board: &str,
        card: &str,
        wanted: &[String],
        cx: &mut Context<Self>,
    ) {
        let Some((machine, project)) = self.board_home(board) else {
            return;
        };
        let set = boards::Request::set_blockers {
            project,
            board: board.to_owned(),
            card: card.to_owned(),
            blockers: wanted.to_vec(),
        };
        self.call_boards(machine, Some(board), set, cx).detach();
    }

    /// Take card `card` off board `board`, and off the lists of every card
    /// naming it.
    pub fn remove_card(&mut self, board: &str, card: &str, cx: &mut Context<Self>) {
        let Some((machine, project)) = self.board_home(board) else {
            return;
        };
        let remove = boards::Request::remove_card {
            project,
            board: board.to_owned(),
            card: card.to_owned(),
        };
        self.call_boards(machine, Some(board), remove, cx).detach();
    }
}

//! The question asked before a delete. Raised from the pane header's `···` and
//! from a card's, so it lives beside neither.

#[cfg(unix)]
use crate::model::machines;
use crate::{
    model::{
        host::Answered as _,
        project::Machine,
        session::SessionId,
        workspace::{Entry, Showing},
    },
    view::{
        kit::{dialog::Dialog, text},
        sidebar::{Group, Row},
        window::root::Cydonia,
    },
};
use artifact::project::fs;
use bezel::{
    gpui::{
        App, Context, DismissEvent, EventEmitter, FocusHandle, Focusable, WeakEntity, Window, div,
        prelude::*, px,
    },
    theme::{TextStyle, Theme, Typeset},
    ui::popover::{self, DialogActions},
};
#[cfg(unix)]
use cupola::client::host::HostId;

/// What a pending delete is aimed at.
#[derive(Clone)]
pub(crate) enum Doomed {
    /// A board, session, article or table, by the row the header's `···` acts
    /// on.
    Entry(Row),
    /// One card, by the board it is on and its own id.
    Card(String, String),
    /// One artboard, by its design and its own id.
    Artboard(Entry, String),
    /// One file brought into a film, by its film and its name.
    FilmFile(Entry, String),
    /// One column, by the board it is on and its own id.
    Column(String, String),
    /// A session's last turn, by the session and the item its message is.
    Turn(SessionId, usize),
    /// Several at once — what the library's selection deletes.
    Many(Vec<Doomed>),
    /// A label, off every entry in every open project carrying it.
    Label(String),
    /// An agent identity, by its id.
    Identity(Machine, String),
    /// A saved server, by its id.
    #[cfg(unix)]
    Server(HostId),
}

/// A delete that has been asked for and not yet agreed to, as a modal.
pub(crate) struct Confirm {
    doomed: Doomed,
    /// What to call it. Taken when the question is asked, not when it draws.
    label: String,
    /// Where it lives, on its own line in the mono face. Nothing for what has
    /// no place on disk to point at.
    goes: Option<String>,
    /// The sentence under it.
    note: String,
    root: WeakEntity<Cydonia>,
    focus: FocusHandle,
}

impl EventEmitter<DismissEvent> for Confirm {}

impl Focusable for Confirm {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl Render for Confirm {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = Theme::of(cx).clone();
        let dialog = Dialog {
            id: "delete-dialog",
            wide: false,
            title: popover::dialog_title(&theme, format!("Delete {}?", self.label))
                .into_any_element(),
            // Quoted rather than spoken: the mono face says this is a thing on
            // disk, not a turn of phrase.
            body: self
                .goes
                .clone()
                .map(|goes| {
                    div()
                        .px(px(8.))
                        .py(px(5.))
                        .rounded(px(Theme::control_radius()))
                        .border_1()
                        .border_color(theme.border)
                        .bg(theme.surface_raised)
                        .text_style(TextStyle::Subheadline)
                        .font_family(theme.font_mono.clone())
                        .text_color(theme.text_muted)
                        .child(goes)
                        .into_any_element()
                })
                .into_iter()
                .chain([popover::dialog_body(&theme, self.note.clone()).into_any_element()])
                .collect(),
            actions: DialogActions::new("delete", "Delete")
                .cancel(cx.listener(|_, _, _, cx| cx.emit(DismissEvent)))
                .on_confirm(cx.listener(|this, _, window, cx| {
                    let doomed = this.doomed.clone();
                    let _ = this
                        .root
                        .update(cx, |root, cx| root.delete_doomed(&doomed, window, cx));
                    cx.emit(DismissEvent);
                }))
                .into_any_element(),
        }
        .show(
            &theme,
            window,
            cx.listener(|_, _, _, cx| cx.emit(DismissEvent)),
            cx,
        );
        div().track_focus(&self.focus).child(dialog)
    }
}

impl Cydonia {
    /// Raise the question. Delete is the one thing here that cannot be taken
    /// back — Archive, right above it, is the reversible answer.
    pub(crate) fn ask_delete(&mut self, entry: &Row, window: &mut Window, cx: &mut Context<Self>) {
        let label = entry.label(self.workspace.read(cx), cx);
        let (goes, note) = self.goes_with(entry, cx);
        self.ask(
            Confirm {
                doomed: Doomed::Entry(entry.clone()),
                label,
                goes,
                note,
                root: cx.entity().downgrade(),
                focus: cx.focus_handle(),
            },
            window,
            cx,
        );
    }

    /// The same for several entries and cards at once.
    pub(crate) fn ask_delete_many(
        &mut self,
        doomed: Vec<Doomed>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if doomed.is_empty() {
            return;
        }
        let label = text::count(doomed.len(), "item", "items");
        self.ask(
            Confirm {
                doomed: Doomed::Many(doomed),
                label,
                goes: None,
                note: "Every file goes with them. This cannot be undone.".to_owned(),
                root: cx.entity().downgrade(),
                focus: cx.focus_handle(),
            },
            window,
            cx,
        );
    }

    /// Put `confirm` up, closing any menu it was asked from.
    fn ask(&mut self, confirm: Confirm, window: &mut Window, cx: &mut Context<Self>) {
        self.close_menu(cx);
        self.toggle_modal(window, cx, |_, _| confirm);
    }

    /// Carry out a delete that has been agreed to.
    fn delete_doomed(&mut self, doomed: &Doomed, window: &mut Window, cx: &mut Context<Self>) {
        match doomed {
            Doomed::Entry(entry) => self.delete_entry(entry, window, cx),
            Doomed::Card(board, card) => self.delete_card(board, card, cx),
            Doomed::Artboard(design, artboard) => {
                self.workspace
                    .update(cx, |workspace, cx| {
                        workspace.remove_design_artboard(design, artboard, cx)
                    })
                    .answered_in(self, window, cx, |this, removed, window, cx| {
                        if let Err(error) = removed {
                            this.show_error("Cannot delete artboard".into(), error, window, cx);
                        }
                    })
                    .detach();
            }
            Doomed::FilmFile(film, file) => {
                self.workspace
                    .update(cx, |workspace, cx| {
                        workspace.remove_film_file(film, file, cx)
                    })
                    .answered_in(self, window, cx, |this, removed, window, cx| {
                        if let Err(error) = removed {
                            this.show_error("Cannot delete file".into(), error, window, cx);
                        }
                    })
                    .detach();
            }
            Doomed::Column(board, column) => self.drop_column(board, column, cx),
            Doomed::Turn(id, at) => self.rewind(*id, *at, window, cx),
            Doomed::Identity(machine, id) => {
                let workspace = self.workspace.read(cx);
                let sessions: Vec<Row> = workspace
                    .identity_open_sessions(id, cx)
                    .iter()
                    .filter_map(|chat| {
                        Some(Row::Entry {
                            project: workspace.projects[workspace.project_of(chat.session)?].id,
                            showing: Showing::Session(chat.session),
                        })
                    })
                    .collect();
                for session in &sessions {
                    self.archive_entry(session, true, window, cx);
                }
                self.workspace.update(cx, |workspace, cx| {
                    workspace.remove_identity(*machine, id, cx)
                });
            }
            Doomed::Label(name) => {
                self.workspace
                    .update(cx, |workspace, cx| workspace.delete_label(name, cx));
                if let Some(library) = &self.library {
                    library.update(cx, |library, cx| {
                        library.drop_label_filter(name);
                        cx.notify();
                    });
                }
            }
            Doomed::Many(all) => {
                for doomed in all {
                    self.delete_doomed(doomed, window, cx);
                }
            }
            #[cfg(unix)]
            Doomed::Server(id) => {
                let Some(machines) = machines::of(cx) else {
                    return;
                };
                let removed = machines.update(cx, |machines, cx| machines.remove(*id, cx));
                if let Err(error) = removed {
                    self.show_error(
                        "Cannot remove server".into(),
                        format!("{error:#}"),
                        window,
                        cx,
                    );
                }
            }
        }
    }

    /// The same for a saved server, by its id and its ssh target, with `open`
    /// of its projects open.
    #[cfg(unix)]
    pub(crate) fn ask_delete_server(
        &mut self,
        id: HostId,
        place: String,
        open: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let note = match open {
            0 => "It is disconnected and forgotten. Its folders stay on it.".to_owned(),
            n => format!(
                "It is disconnected and forgotten, and its {} close. Its folders stay on it.",
                text::count(n, "open project", "open projects")
            ),
        };
        self.ask(
            Confirm {
                label: format!("the server \u{201c}{place}\u{201d}"),
                doomed: Doomed::Server(id),
                goes: None,
                note,
                root: cx.entity().downgrade(),
                focus: cx.focus_handle(),
            },
            window,
            cx,
        );
    }

    /// The same for an agent identity `machine` keeps, by its id and its name.
    pub(crate) fn ask_delete_identity(
        &mut self,
        machine: Machine,
        id: String,
        name: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let open = self
            .workspace
            .read(cx)
            .identity_open_sessions(&id, cx)
            .len();
        let note = match open {
            0 => "The library still lists its sessions. This cannot be undone.".to_owned(),
            1 => "Its open session is archived. The library still lists it. This cannot be \
                undone."
                .to_owned(),
            n => format!(
                "Its {} are archived. The library still lists them. This cannot be undone.",
                text::count(n, "open session", "open sessions")
            ),
        };
        self.ask(
            Confirm {
                label: format!("the agent \u{201c}{name}\u{201d}"),
                doomed: Doomed::Identity(machine, id),
                goes: None,
                note,
                root: cx.entity().downgrade(),
                focus: cx.focus_handle(),
            },
            window,
            cx,
        );
    }

    /// The same for a label, carried by `count` entries.
    pub(crate) fn ask_delete_label(
        &mut self,
        name: String,
        count: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.ask(
            Confirm {
                label: format!("the label \u{201c}{name}\u{201d}"),
                doomed: Doomed::Label(name),
                goes: None,
                note: format!(
                    "It comes off the {} carrying it. This cannot be undone.",
                    text::count(count, "entry", "entries")
                ),
                root: cx.entity().downgrade(),
                focus: cx.focus_handle(),
            },
            window,
            cx,
        );
    }

    /// The same for one card, which has no file of its own to quote — it lives
    /// inside the board's.
    pub(crate) fn ask_delete_card(
        &mut self,
        on: &str,
        card: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let label = self
            .workspace
            .read(cx)
            .board_at(on, cx)
            .and_then(|board| Some((board, board.card(card)?)))
            .map(|(board, found)| board.handle_of(found).unwrap_or_else(|| found.text.clone()))
            .unwrap_or_default();
        self.ask(
            Confirm {
                doomed: Doomed::Card(on.to_owned(), card.to_owned()),
                label,
                goes: None,
                note: "This cannot be undone.".to_owned(),
                root: cx.entity().downgrade(),
                focus: cx.focus_handle(),
            },
            window,
            cx,
        );
    }

    /// The same for one artboard of a design, whose folder goes with it.
    pub(crate) fn ask_delete_artboard(
        &mut self,
        design: Entry,
        artboard: String,
        title: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let goes = Some(format!(".cydonia/designs/{}/{artboard}/", design.id));
        self.ask(
            Confirm {
                doomed: Doomed::Artboard(design, artboard),
                label: format!("the artboard \u{201c}{title}\u{201d}"),
                goes,
                note: "Every file goes with it. This cannot be undone.".to_owned(),
                root: cx.entity().downgrade(),
                focus: cx.focus_handle(),
            },
            window,
            cx,
        );
    }

    /// The same for file `name` brought into the film `entry` names.
    pub(crate) fn ask_delete_film_file(
        &mut self,
        entry: Entry,
        name: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let film = self.workspace.read(cx).film_entity(&entry);
        let Some((film, file)) = film
            .map(|film| film.read(cx))
            .and_then(|film| Some((film, film.file(name)?)))
        else {
            return;
        };
        let note = if film.sounds.iter().any(|sound| sound.file == name) {
            "It comes off the tracks wherever it plays. This cannot be undone."
        } else if !file.shots.is_empty() {
            "The shots using it keep copies of their own. This cannot be undone."
        } else {
            "This cannot be undone."
        };
        let goes = format!(".cydonia/films/{}/{}", film.id, file.path().display());
        self.ask(
            Confirm {
                label: format!("the file \u{201c}{name}\u{201d}"),
                doomed: Doomed::FilmFile(entry, name.to_owned()),
                goes: Some(goes),
                note: note.to_owned(),
                root: cx.entity().downgrade(),
                focus: cx.focus_handle(),
            },
            window,
            cx,
        );
    }

    /// The same for one lane. A lane is only droppable while
    /// it is empty — see [`artifact::board::Board::remove_column`] — so nothing
    /// in here speaks for the cards.
    pub(crate) fn ask_delete_column(
        &mut self,
        on: &str,
        column: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let label = self
            .workspace
            .read(cx)
            .board_at(on, cx)
            .and_then(|board| board.column(column))
            .map(|column| column.name.clone())
            .unwrap_or_default();
        self.ask(
            Confirm {
                doomed: Doomed::Column(on.to_owned(), column.to_owned()),
                label,
                goes: None,
                note: "This cannot be undone.".to_owned(),
                root: cx.entity().downgrade(),
                focus: cx.focus_handle(),
            },
            window,
            cx,
        );
    }

    /// Take a session's last message back into its composer. Asked first when
    /// a reply goes with it.
    pub(crate) fn ask_rewind(
        &mut self,
        id: SessionId,
        at: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let answered = self
            .workspace
            .read(cx)
            .session(id, cx)
            .is_some_and(|chat| chat.items.len() > at + 1);
        if !answered {
            self.rewind(id, at, window, cx);
            return;
        }
        self.ask(Confirm {
            doomed: Doomed::Turn(id, at),
            label: "the last turn".to_owned(),
            goes: None,
            note: "The reply goes with it, and the agent restarts without it. Files it changed stay changed."
                .to_owned(),
            root: cx.entity().downgrade(),
            focus: cx.focus_handle(),
        }, window, cx);
    }

    fn rewind(&mut self, id: SessionId, at: usize, window: &mut Window, cx: &mut Context<Self>) {
        self.workspace
            .update(cx, |workspace, cx| workspace.rewind_session(id, at, cx))
            .answered_in(self, window, cx, move |this, text, window, cx| {
                if let Some(text) = text {
                    this.begin_message(id, text, window, cx);
                }
            })
            .detach();
    }

    /// Where this entry lives and what to say about losing it: a path under
    /// `.cydonia/`, or for a table the database it is dropped out of.
    fn goes_with(&self, entry: &Row, cx: &App) -> (Option<String>, String) {
        const UNDONE: &str = "This cannot be undone.";
        let workspace = self.workspace.read(cx);
        let at = |path: Option<String>| (path, UNDONE.to_owned());
        let located = entry.located(self.workspace.read(cx));
        let open = located.and_then(|(project, _)| workspace.projects.get(project));
        let ix = located.map_or(0, |(_, ix)| ix);
        match entry {
            // A space holds none of what it arranges, so nothing but the
            // arrangement itself goes.
            Row::Group(Group::Space(id)) => workspace
                .space_by_id(id)
                .map(|space| {
                    (
                        // Beside the config, not in a project: a space spans
                        // them — see [`crate::model::spaces`].
                        Some(format!("~/.config/cydonia/spaces/{}.toml", space.id)),
                        format!("The entries it arranges stay where they are. {UNDONE}"),
                    )
                })
                .unwrap_or_else(|| at(None)),
            Row::Entry {
                showing: Showing::Session(id),
                ..
            } => open
                .and_then(|open| open.session(id.id, cx))
                .and_then(|chat| chat.filed())
                .map(|record| at(Some(format!(".cydonia/sessions/{record}.json"))))
                // A session is filed from its first turn — `flush` leaves
                // early while there are no items. So this one has had none, not
                // a kind that goes unwritten.
                .unwrap_or_else(|| {
                    (
                        None,
                        format!("It has had no turn, so nothing on disk goes with it. {UNDONE}"),
                    )
                }),
            Row::Entry {
                showing: Showing::Board(_),
                ..
            } => at(open
                .and_then(|open| open.boards.get(ix))
                .map(|board| format!(".cydonia/boards/{}/", board.id))),
            Row::Entry {
                showing: Showing::Article(_),
                ..
            } => at(open
                .and_then(|open| open.articles.get(ix))
                .and_then(|article| article.path.parent())
                .and_then(|dir| dir.file_name())
                .map(|dir| format!(".cydonia/articles/{}/", dir.to_string_lossy()))),
            Row::Entry {
                showing: Showing::Canvas(id),
                ..
            } => at(Some(format!(".cydonia/canvases/{id}/"))),
            Row::Entry {
                showing: Showing::Design(id),
                ..
            } => at(Some(format!(".cydonia/designs/{id}/"))),
            Row::Entry {
                showing: Showing::Film(id),
                ..
            } => at(Some(format!(".cydonia/films/{id}/"))),
            // Dropped out of the database rather than unlinked: the file is
            // where to look, not what goes.
            Row::Entry {
                showing: Showing::Table(_),
                ..
            } => {
                let table = open
                    .and_then(|open| open.tables.get(ix))
                    .map(|held| &held.table.read(cx).record);
                let rows = text::count(table.map_or(0, |table| table.rows) as usize, "row", "rows");
                (
                    table.map(|table| format!("{} in .cydonia/{}", table.key, fs::DATA)),
                    format!("Its {rows} are dropped; other tables and the database stay. {UNDONE}"),
                )
            }
            Row::Group(Group::Project(_) | Group::Team(_))
            | Row::App(_)
            | Row::Agent(..)
            | Row::Heading(_) => (None, UNDONE.to_owned()),
        }
    }
}

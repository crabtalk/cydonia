//! What the window does to an entry: open it, put it away, delete it, pin
//! it, name it, and the rows of its menu — whichever view's menu asked.

use crate::{
    model::{
        host::Answered as _,
        project::Machine,
        session::SessionId,
        workspace::{Entry, Member, Opening, Showing},
    },
    view::{
        article::TogglePlainText,
        design::{DesignView, Rendered},
        film::FilmView,
        keymap::{self, Command},
        kit::{menu, rename::Renaming, stamp, text},
        sidebar::{Group, Lit, Row},
        window::root::{Cydonia, EditAgent, NewSession},
    },
};
use artifact::{
    board::{Page, View},
    design::Package,
    kind::Kind,
    web::Viewport,
};
use bezel::{
    gpui::{App, Context, Entity, Window},
    ui::{icons, menu::Item},
};

/// Which view's menu an entry's rows are for.
#[derive(Clone, PartialEq)]
pub(crate) enum Host {
    /// A row in the sidebar.
    Sidebar,
    /// A row in the library.
    Library,
    /// A tab, by the entry it is on: its title row's `···`, or its tab in
    /// the strip.
    Tab(Member),
}

impl Cydonia {
    /// The menu under a session's title, where the session `entry` shows runs
    /// as an agent: "New session", then the agent's sessions still in use,
    /// most recently touched first, the one `entry` shows checked. Picking
    /// one shows it in `entry`'s place.
    pub(crate) fn session_switch_rows(
        &self,
        entry: &Member,
        window: &Window,
        cx: &App,
    ) -> Vec<(Item, menu::Act)> {
        let workspace = self.workspace.read(cx);
        let Some(identity) = workspace.identity_shown(entry, cx) else {
            return Vec::new();
        };
        let mut sessions = workspace.identity_open_sessions(&identity, cx);
        sessions.sort_by_key(|chat| std::cmp::Reverse(chat.touched()));
        let shown = workspace.showing_of(entry, cx).map(|(_, showing)| showing);
        let new = (entry.clone(), identity);
        let mut rows = vec![
            menu::row::<Cydonia>(
                Item::action("New session")
                    .with_shortcut(&NewSession, window, cx)
                    .pinned(),
                move |root, window, cx| root.new_session_in(&new.0, &new.1, window, cx),
            ),
            menu::row::<Cydonia>(Item::Separator, |_, _, _| {}),
        ];
        rows.extend(sessions.into_iter().map(|chat| {
            let (from, to) = (entry.clone(), chat.session);
            menu::row::<Cydonia>(
                Item::action(chat.label()).checked(shown == Some(Showing::Session(chat.session))),
                move |root, window, cx| root.switch_session(&from, to, window, cx),
            )
        }));
        rows
    }

    /// Show session `to` where `from` stands: in its tab, or its pane. A
    /// session a space already holds is shown there instead.
    pub(crate) fn switch_session(
        &mut self,
        from: &Member,
        to: SessionId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let minted = self
            .workspace
            .update(cx, |workspace, cx| workspace.mint_record(to, cx));
        let from = from.clone();
        minted
            .answered_in(self, window, cx, move |this, record, window, cx| {
                record?;
                let member = this.workspace.read(cx).member_of_session(to, cx)?;
                if member != from && this.workspace.read(cx).space_holding(&member).is_some() {
                    this.select_session(to, Opening::Preview, window, cx);
                    return Some(());
                }
                if member != from {
                    this.workspace
                        .update(cx, |workspace, cx| workspace.repoint_tab(&from, member, cx));
                }
                this.select_session(to, Opening::Kept, window, cx);
                Some(())
            })
            .detach();
    }

    /// Start a session as the identity with this id, in the mode
    /// [`Cydonia::with_session_mode`] answers, shown where `from` stands.
    pub(crate) fn new_session_in(
        &mut self,
        from: &Member,
        identity: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let machine = self
            .workspace
            .read(cx)
            .showing_of(from, cx)
            .and_then(|(ix, _)| self.workspace.read(cx).projects.get(ix))
            .map_or(Machine::Local, |project| project.machine);
        let (from, asked) = (from.clone(), identity.to_owned());
        let start = move |this: &mut Self, mode, window: &mut Window, cx: &mut Context<Self>| {
            let from = from.clone();
            this.workspace
                .update(cx, |workspace, cx| {
                    workspace.new_session_as(machine, &asked, None, mode, true, cx)
                })
                .answered_in(this, window, cx, move |this, id, window, cx| {
                    if let Some(id) = id {
                        this.switch_session(&from, id, window, cx);
                    }
                })
                .detach();
        };
        self.with_session_mode(machine, identity, start, window, cx);
    }

    /// What the window is showing, as the sidebar's rows light against it.
    pub(crate) fn lit(&self, cx: &App) -> Lit {
        Lit {
            library: self.library_shown(cx),
            focused: self.focused_entry(cx),
            open: self
                .leaves
                .iter()
                .map(|leaf| leaf.read(cx).entry.clone())
                .collect(),
        }
    }

    /// The sidebar's list as it stands.
    pub(crate) fn list<'a>(&self, cx: &'a App) -> crate::view::sidebar::List<'a> {
        crate::view::sidebar::List::new(&self.workspace, &self.search, cx)
    }

    /// Open what a row points at — what a keyboard step does with its landing.
    /// The pointer never comes through here: each row carries its own
    /// `on_click`, which needs no [`Row`] to know what it is.
    pub(crate) fn open_row(
        &mut self,
        row: &Row,
        opening: Opening,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let workspace = self.workspace.read(cx);
        match row {
            Row::Group(Group::Project(path)) => {
                if let Some(ix) = workspace.project_ix(*path) {
                    self.select_project(ix, cx);
                }
            }
            Row::Entry {
                showing: Showing::Session(id),
                ..
            } => self.select_session(*id, opening, window, cx),
            Row::Entry { showing, .. } => {
                let Some((project, ix)) = row.located(self.workspace.read(cx)) else {
                    return;
                };
                match showing {
                    Showing::Board(_) => self.open_board(project, ix, opening, window, cx),
                    Showing::Article(_) => self.open_article(project, ix, opening, window, cx),
                    Showing::Table(_) => self.open_table(project, ix, opening, window, cx),
                    Showing::Canvas(_) => self.open_canvas(project, ix, opening, window, cx),
                    Showing::Design(id) | Showing::Film(id) => {
                        self.enter_member(
                            Member::new(
                                self.workspace.read(cx).projects[project].id,
                                showing.kind(),
                                id.clone(),
                            ),
                            opening,
                            window,
                            cx,
                        );
                    }
                    Showing::Session(_) => {}
                }
            }
            Row::Group(Group::Space(id)) => {
                if let Some(ix) = workspace.space_ix(id) {
                    self.open_space(ix, window, cx);
                }
            }
            Row::App(id) => self.open_app(id, opening, window, cx),
            Row::Agent(id) => {
                if let Some(session) = workspace.latest_session(id, cx) {
                    self.select_session(session, opening, window, cx);
                }
            }
            // A heading over a section, and nothing to open.
            Row::Group(Group::Team(_)) | Row::Heading(_) => {}
        }
    }

    /// Pin an entry to the top of its project's list, or let it back down.
    fn pin_entry(&mut self, entry: &Row, on: bool, cx: &mut Context<Self>) {
        let Row::Entry { project, showing } = entry else {
            return;
        };
        self.workspace.update(cx, |workspace, cx| {
            if let Some(project) = workspace.project_ix(*project) {
                workspace.pin(project, showing.clone(), on, cx);
            }
        });
    }

    /// Everything an entry can have done to it, for the menu `host` names:
    /// a pane's title row, a sidebar or library row, a window tab. One builder for all
    /// of them, so a command reachable in one is reachable in every other.
    pub(crate) fn entry_rows(
        &self,
        host: Host,
        entry: &Row,
        archived: bool,
        cx: &App,
    ) -> Vec<(Item, menu::Act)> {
        // `../desktop`'s rule for what a `···` may carry: only commands with no
        // affordance on the object. An article's title is the head of its own
        // page and a board's name in its title row opens its identity panel, so
        // neither is offered a second route here. Everywhere else the name is
        // display-only and this is the way.
        // An app's name is its server's, and it is not filed or pinned.
        let app = matches!(entry, Row::App(_));
        let terminal = entry.terminal_run(self.workspace.read(cx), cx);
        let named = !app
            && !matches!(
                entry.showing(),
                Some(Showing::Article(_) | Showing::Board(_))
            );
        // A page's measure and how it is being read: [`Self::set_full_width`]
        // and [`Self::plain_text`] act on the focused pane's page, so a tab's
        // menu has them only while its tab is the one focused, and a row's
        // menu never.
        let page = match &host {
            Host::Sidebar | Host::Library => false,
            Host::Tab(tab) => self.focused_entry(cx).as_ref() == Some(tab),
        };

        // ── how the open page is shown ──
        let mut shown: Vec<(Item, menu::Act)> = Vec::new();
        if matches!(entry.showing(), Some(Showing::Article(_))) && page {
            let plain_chord = keymap::label(
                Command::PlainText,
                &self.workspace.read(cx).settings.shortcuts,
                cx,
            )
            .unwrap_or_default();
            // The markdown itself, for the times the document is in the way of
            // it. Above the width, which is about the page rather than what is
            // being edited on it.
            shown.push(menu::row::<Cydonia>(
                Item::action("Plain text")
                    .with_icon(icons::text::Code)
                    .with_keystroke(plain_chord)
                    .checked(self.plain_text(cx).unwrap_or_default()),
                move |this, window, cx| this.toggle_plain_text(&TogglePlainText, window, cx),
            ));
            // The page the focused pane is on, which is what these rows act on
            // — see [`Cydonia::pane_doc`].
            let held = self.pane_doc(cx).and_then(|article| article.full_width);
            let wide = held.unwrap_or(self.workspace.read(cx).wide_pages);
            shown.push(menu::row::<Cydonia>(
                Item::action("Full width")
                    .with_icon(icons::layout::UnfoldHorizontal)
                    .checked(wide),
                move |this, _, cx| this.set_full_width(Some(!wide), cx),
            ));
            // Only for a page carrying a measure of its own. On every other
            // page it is already what is happening, and a row that undoes
            // nothing is a row nobody can read the point of.
            if held.is_some() {
                shown.push(menu::row::<Cydonia>(
                    Item::action("Use default width").with_icon(icons::layout::Columns2),
                    move |this, _, cx| this.set_full_width(None, cx),
                ));
            }
            // Only where there is none. A page that has one is changed from
            // the picture itself, which is on screen and has nowhere else it
            // could mean — see `article::cover_controls`.
            if self
                .pane_doc(cx)
                .is_some_and(|article| article.cover.is_none())
            {
                shown.push(menu::row::<Cydonia>(
                    Item::action("Add cover").with_icon(icons::files::ImagePlus),
                    move |this, _, cx| this.shuffle_cover(cx),
                ));
            }
        }
        if let Some(Showing::Board(_)) = entry.showing()
            && !matches!(host, Host::Sidebar | Host::Library)
            && let Some((project, ix)) = entry.located(self.workspace.read(cx))
            && let Some((id, view, described)) = self
                .workspace
                .read(cx)
                .board_in(project, ix, cx)
                .map(|board| (board.id.clone(), board.view, !board.description.is_empty()))
        {
            if let Some(board) = self
                .workspace
                .read(cx)
                .board_member(project, ix)
                .and_then(Member::into_entry)
            {
                let on = match &host {
                    Host::Tab(tab) => Some(tab.clone()),
                    Host::Sidebar | Host::Library => None,
                };
                let label = match described {
                    true => "Description",
                    false => "Add description",
                };
                shown.push(menu::row::<Cydonia>(
                    Item::action(label).with_icon(icons::text::Book),
                    move |this, window, cx| {
                        this.open_page(on.as_ref(), board.clone(), Page::Description, window, cx)
                    },
                ));
            }
            shown.push(menu::switch::<Cydonia, _>(
                "View",
                icons::layout::LayoutList,
                vec![
                    (
                        View::Lanes,
                        icons::development::SquareKanban.into(),
                        "Lanes",
                    ),
                    (View::List, icons::layout::LayoutList.into(), "List"),
                ],
                view,
                true,
                move |this, view, _, cx| this.set_board_view(&id, view, cx),
            ));
        }

        let run = match entry {
            Row::App(id) => self
                .workspace
                .read(cx)
                .app_page(id)
                .map(|(_, page)| page.run.clone()),
            _ => None,
        };
        // An MCP server's apps are its own to offer.
        let served = run.is_some();
        if let Some(run) = run {
            shown.push(menu::row::<Cydonia>(
                Item::action("Open again").with_icon(icons::arrows::RefreshCw),
                move |_, _, cx| run.update(cx, |run, cx| run.reopen(cx)),
            ));
        }

        // ── the entry itself ──
        let mut held: Vec<(Item, menu::Act)> = Vec::new();
        if named {
            held.push(menu::row::<Cydonia>(
                Item::action("Rename").with_icon(icons::text::SquarePen),
                {
                    let entry = entry.clone();
                    let host = host.clone();
                    move |this, window, cx| this.rename_entry(&entry, &host, window, cx)
                },
            ));
        }
        // A session no identity owns, made the first of a new one's.
        if let Some(Showing::Session(id)) = entry.showing()
            && id.machine == Machine::Local
            && self
                .workspace
                .read(cx)
                .session(*id, cx)
                .is_some_and(|chat| chat.identity.is_none())
        {
            let from = id.id;
            held.push(menu::row::<Cydonia>(
                Item::action("Make agent from this…").with_icon(icons::development::Bot),
                move |this, window, cx| {
                    let edit = EditAgent {
                        machine: Machine::Local,
                        id: None,
                        from: Some(from),
                        workspace: None,
                        team: None,
                    };
                    this.edit_agent_action(&edit, window, cx)
                },
            ));
        }
        if let Row::Entry {
            project,
            showing: Showing::Design(id),
        } = entry
        {
            let design = Entry {
                project: *project,
                kind: Kind::Design,
                id: id.clone(),
            };
            // A PNG or PDF is rendered from a page on screen: offered where a
            // pane has the design open.
            let rendered = self.design_view_of(&design, cx).map(|view| {
                (
                    view.read(cx).viewport(cx),
                    Cydonia::export_design_rendered as ExportRendered<Cydonia>,
                )
            });
            held.push(export_rows(design, None, rendered, Cydonia::export_design));
        }
        if let Row::Entry {
            project,
            showing: Showing::Film(id),
        } = entry
        {
            let film = Entry {
                project: *project,
                kind: Kind::Film,
                id: id.clone(),
            };
            // Drawn from the frame and with the progress of a pane that has
            // the film open.
            if let Some(view) = self.film_view_of(&film, cx) {
                held.extend(view.read(cx).export_menu(cx));
            }
        }
        if let Row::Entry {
            project,
            showing: Showing::Table(key),
        } = entry
        {
            let table = Entry {
                project: *project,
                kind: Kind::Table,
                id: key.clone(),
            };
            held.push(menu::row::<Cydonia>(
                Item::action("Export as XLSX…").with_icon(icons::arrows::Download),
                move |this, window, cx| this.export_table(table.clone(), window, cx),
            ));
        }
        // Only for an entry still in hand: what is put away is not held at
        // the top of anything.
        if !archived && !app && entry.showing().is_some() {
            let pinned = entry.pinned(self.workspace.read(cx), cx);
            let pin = match pinned {
                true => Item::action("Unpin").with_icon(icons::navigation::PinOff),
                false => Item::action("Pin to top").with_icon(icons::navigation::Pin),
            };
            let entry = entry.clone();
            held.push(menu::row::<Cydonia>(pin, move |this, _, cx| {
                this.pin_entry(&entry, !pinned, cx)
            }));
        }
        let put = match (terminal, archived) {
            (true, _) => Item::action("Terminate").with_icon(icons::multimedia::CircleStop),
            (false, true) => Item::action("Unarchive").with_icon(icons::files::ArchiveRestore),
            (false, false) => Item::action("Archive").with_icon(icons::files::Archive),
        };
        if !app {
            held.push(menu::row::<Cydonia>(put, {
                let entry = entry.clone();
                move |this, window, cx| {
                    this.archive_entry(&entry, !archived, window, cx);
                }
            }));
        }
        // Into any other open project, the folder and its pictures with it.
        if let Some(Showing::Article(_)) = entry.showing()
            && let Some((project, ix)) = entry.located(self.workspace.read(cx))
        {
            let targets: Vec<(Item, menu::Act)> = self
                .workspace
                .read(cx)
                .projects
                .iter()
                .enumerate()
                .filter(|(at, _)| *at != project)
                .map(|(to, open)| {
                    menu::row::<Cydonia>(
                        Item::action(open.name.clone()).with_icon(icons::files::Folder),
                        move |this, _, cx| {
                            this.workspace.update(cx, |workspace, cx| {
                                workspace.move_article(project, ix, to, cx)
                            });
                        },
                    )
                })
                .collect();
            if !targets.is_empty() {
                held.push(menu::submenu(
                    "Move to",
                    icons::arrows::ArrowRightLeft,
                    targets,
                ));
            }
        }

        // ── where it is on disk ──
        let disk: Vec<(Item, menu::Act)> = entry
            .place(self.workspace.read(cx), cx)
            .map(|path| menu::on_disk(path).into_iter().collect())
            .unwrap_or_default();

        // Alone, so it is never the row beside the one meant.
        let mut delete: Vec<(Item, menu::Act)> = Vec::new();
        if !served {
            let entry = entry.clone();
            delete.push(menu::row::<Cydonia>(
                Item::action("Delete").with_icon(icons::files::Trash),
                move |this, window, cx| this.ask_delete(&entry, window, cx),
            ));
        }
        // ── what the open page is, at the foot: read, never chosen ──
        let mut about: Vec<(Item, menu::Act)> = Vec::new();
        if matches!(entry.showing(), Some(Showing::Article(_)))
            && page
            && let Some(article) = self.pane_doc(cx)
        {
            if let Some(words) = article.words() {
                about.push(menu::note(text::count(words, "word", "words")));
            }
            about.push(menu::note(format!(
                "Edited {}",
                stamp::full(article.touched)
            )));
            if let Some(created) = article.created {
                about.push(menu::note(format!("Created {}", stamp::full(created))));
            }
        }

        menu::sections([shown, held, disk, delete, about])
    }

    /// Drop an entry, file and all. Deleting the session on screen lands on
    /// the first remaining entry in the sidebar's displayed order.
    pub(crate) fn delete_entry(
        &mut self,
        entry: &Row,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.commit(cx);
        let located = entry.located(self.workspace.read(cx));
        let landing_project = match (entry, located) {
            (
                Row::Entry {
                    showing: Showing::Session(_),
                    ..
                },
                Some((project, _)),
            ) if self.lit(cx).in_front(entry, self.workspace.read(cx), cx) => Some(project),
            _ => None,
        };
        let member = entry.member(self.workspace.read(cx), cx);
        let arranged = self.put_away_arranged(member.as_ref(), window, cx);
        let landing_project = landing_project.filter(|_| !arranged);
        self.workspace.update(cx, |workspace, cx| {
            if let Some(member) = &member {
                workspace.drop_from_spaces(member, cx);
            }
            match (entry, located) {
                (
                    Row::Entry {
                        showing: Showing::Session(id),
                        ..
                    },
                    _,
                ) => workspace.close_session(*id, cx),
                (Row::Entry { showing, .. }, Some((project, ix))) => match showing {
                    Showing::Board(_) => workspace.delete_board(project, ix, cx),
                    Showing::Article(_) => workspace.delete_article(project, ix, cx),
                    Showing::Table(_) => workspace.delete_table(project, ix, cx),
                    Showing::Canvas(_) => workspace.delete_canvas(project, ix, cx),
                    Showing::Design(_) => workspace.delete_design(project, ix, cx),
                    Showing::Film(_) => workspace.delete_film(project, ix, cx),
                    Showing::Session(_) => {}
                },
                (Row::Group(Group::Space(id)), _) => workspace.delete_space_id(id, cx),
                (Row::Entry { .. }, None)
                | (
                    Row::Group(Group::Project(_)) | Row::App(_) | Row::Agent(_) | Row::Heading(_),
                    _,
                ) => {}
                (Row::Group(Group::Team(id)), _) => workspace.delete_team(id, cx),
            }
        });
        if let Some(project) = landing_project
            && let Some(landing) = self.open_top_entry(project, window, cx)
        {
            self.sidebar
                .update(cx, |sidebar, cx| sidebar.reveal(&landing, cx));
        }
        cx.notify();
    }

    /// Put the name field on an entry, in the place `host` names: the title
    /// row's own field for a tab's menu, the sidebar's for every other.
    ///
    /// A board opens its identity panel instead, in the pane it is brought to
    /// the front of first.
    fn rename_entry(
        &mut self,
        entry: &Row,
        host: &Host,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Row::Entry {
            showing: Showing::Board(id),
            ..
        } = entry
        {
            if let Some((project, ix)) = entry.located(self.workspace.read(cx)) {
                self.open_board(project, ix, Opening::Preview, window, cx);
                if let Some(tab) = self.leaf().cloned() {
                    tab.update(cx, |tab, cx| tab.open_info(id, window, cx));
                }
            }
            return;
        }
        if let Row::Group(Group::Team(id)) = entry {
            self.edit_team(Some(id.clone()), window, cx);
            return;
        }
        let Some(what) = Renaming::of(entry) else {
            return;
        };
        let tab = match host {
            Host::Tab(member) => self
                .leaves
                .iter()
                .find(|leaf| leaf.read(cx).entry == *member)
                .cloned(),
            Host::Sidebar | Host::Library => None,
        };
        match tab {
            Some(tab) => tab.update(cx, |tab, cx| tab.start_rename(what, window, cx)),
            None => self
                .sidebar
                .update(cx, |sidebar, cx| sidebar.start_rename(what, window, cx)),
        }
    }

    /// Put an entry away, or bring it back. Where the flag lives is each
    /// kind's own business — a board's file, an article's properties, a row in
    /// the store — and the sidebar asks for it the same way.
    pub(crate) fn archive_entry(
        &mut self,
        entry: &Row,
        archived: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // Read before the flag moves: once the entry is away it is no longer
        // what any pane is on.
        let landing = (archived && self.lit(cx).in_front(entry, self.workspace.read(cx), cx))
            .then(|| {
                entry
                    .located(self.workspace.read(cx))
                    .map(|(project, _)| project)
            })
            .flatten();
        // A space takes its members with it. Membership is exclusive — an
        // entry is in one space at a time — so the arrangement owns what it
        // holds, and putting it away that holds nothing would be putting away
        // an empty row.
        //
        // The arrangement itself is dropped rather than put away: a space
        // names entries and holds none, so there is nothing in one to come
        // back to, and it is remade by dragging one entry onto another.
        if let Row::Group(Group::Space(id)) = entry {
            let workspace = self.workspace.read(cx);
            let Some(space) = workspace.space_by_id(id) else {
                return;
            };
            let members: Vec<Row> = space
                .entries()
                .iter()
                .filter_map(|member| Row::of_member(member, workspace, cx))
                .collect();
            for member in &members {
                self.archive_entry(member, archived, window, cx);
            }
            self.workspace
                .update(cx, |workspace, cx| workspace.delete_space_id(id, cx));
            return;
        }
        let Row::Entry { project, showing } = entry else {
            return;
        };
        let saved = match showing {
            Showing::Canvas(id) => {
                let entry = Entry {
                    project: *project,
                    kind: Kind::Canvas,
                    id: id.clone(),
                };
                Some(self.workspace.update(cx, |workspace, cx| {
                    workspace.archive_canvas(&entry, archived, cx)
                }))
            }
            Showing::Design(id) => {
                let entry = Entry {
                    project: *project,
                    kind: Kind::Design,
                    id: id.clone(),
                };
                Some(self.workspace.update(cx, |workspace, cx| {
                    workspace.archive_design(&entry, archived, cx)
                }))
            }
            Showing::Film(id) => {
                let entry = Entry {
                    project: *project,
                    kind: Kind::Film,
                    id: id.clone(),
                };
                Some(self.workspace.update(cx, |workspace, cx| {
                    workspace.archive_film(&entry, archived, cx)
                }))
            }
            _ => None,
        };
        if let Some(saved) = saved {
            let entry = entry.clone();
            saved
                .answered_in(self, window, cx, move |this, saved, window, cx| {
                    if saved {
                        this.put_away(&entry, archived, landing, window, cx);
                    }
                })
                .detach();
            return;
        }
        if let Showing::Table(key) = showing {
            let table = Entry {
                project: *project,
                kind: Kind::Table,
                id: key.clone(),
            };
            if archived {
                for view in self.table_views(cx) {
                    if view.read(cx).table == table {
                        view.update(cx, |view, cx| view.commit_cell(cx));
                    }
                }
            }
            let written = self.workspace.update(cx, |workspace, cx| {
                workspace.archive_table(&table, archived, cx)
            });
            let entry = entry.clone();
            cx.spawn_in(window, async move |this, cx| {
                let result = written.await;
                let _ = this.update_in(cx, |this, window, cx| match result {
                    Ok(()) => this.put_away(&entry, archived, landing, window, cx),
                    Err(error) => this.show_error("Cannot archive table".into(), error, window, cx),
                });
            })
            .detach();
            return;
        }
        self.put_away(entry, archived, landing, window, cx);
    }

    /// Take `entry`, its flag moved, out of the places that hold it up, and
    /// land the pane on `landing`'s top entry where it was in front.
    fn put_away(
        &mut self,
        entry: &Row,
        archived: bool,
        landing: Option<usize>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Row::Entry { project, showing } = entry else {
            return;
        };
        // Putting an entry away takes it out of the places that hold it up:
        // the pins at the top of the list, whatever space arranges it, and its
        // tab in the window's strip.
        let mut arranged = false;
        if archived {
            let member = entry.member(self.workspace.read(cx), cx);
            arranged = self.put_away_arranged(member.as_ref(), window, cx);
            self.workspace.update(cx, |workspace, cx| {
                if let Some(project) = workspace.project_ix(*project) {
                    workspace.unpin_entry(project, showing.clone(), cx);
                }
                if let Some(member) = member {
                    workspace.drop_from_spaces(&member, cx);
                    workspace.close_tab(&member, cx);
                }
            });
        }
        let article = match (showing, entry.located(self.workspace.read(cx))) {
            (Showing::Article(_), Some((project, ix))) => Some(
                self.workspace.read(cx).projects[project].articles[ix]
                    .path
                    .clone(),
            ),
            _ => None,
        };
        self.workspace.update(cx, |workspace, cx| match showing {
            Showing::Session(id) => workspace.archive_session(*id, archived, cx),
            Showing::Board(id) => workspace.archive_board(id, archived, cx),
            Showing::Article(_) => {
                if let Some(path) = article {
                    workspace.archive_article(&path, archived, cx);
                }
            }
            Showing::Table(_) => {}
            Showing::Canvas(_) | Showing::Design(_) | Showing::Film(_) => {}
        });
        // A pane closed in a space has already handed the focus on.
        if let Some(project) = landing.filter(|_| !arranged) {
            self.open_top_entry(project, window, cx);
        }
    }

    /// Close the member's pane when the open space holds it — see
    /// [`Cydonia::close_pane`]. Answers whether it did.
    fn put_away_arranged(
        &mut self,
        member: Option<&Member>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(member) = member.filter(|member| {
            self.arrangement(cx)
                .is_some_and(|space| space.contains(member))
        }) else {
            return false;
        };
        self.close_pane(member, window, cx);
        true
    }

    /// Put the pane on the first entry the project still lists. What the pane
    /// falls back to when the entry it was on is put away —
    /// [`crate::view::sidebar::List::entries`] sorts the archived below the
    /// divider, so the first row is one still in hand or the divider itself.
    /// Answers the row it opened.
    fn open_top_entry(
        &mut self,
        project: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<Row> {
        let top = self
            .list(cx)
            .entries(project)
            .into_iter()
            .find(|row| row.showing().is_some())?;
        self.open_row(&top, Opening::Preview, window, cx);
        Some(top)
    }
}

impl Cydonia {
    /// Write design `entry` — or its artboard `artboard` alone — as `package`
    /// where the person picks, off the main thread. A failure is said in the
    /// window's error dialog.
    pub(crate) fn export_design(
        &mut self,
        entry: Entry,
        artboard: Option<String>,
        package: Package,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let workspace = self.workspace.read(cx);
        let Some(project) = workspace.project(entry.project) else {
            return;
        };
        let Some(design) = workspace
            .design_entity(&entry)
            .map(|held| held.read(cx).clone())
        else {
            return;
        };
        let dir = match project.local_root(cx).design_dir(&entry.id) {
            Ok(dir) => dir,
            Err(error) => {
                self.show_error("Cannot export design".into(), error.to_string(), window, cx);
                return;
            }
        };
        let title = match &artboard {
            Some(id) => design
                .artboards
                .iter()
                .find(|held| held.id == *id)
                .map_or_else(|| design.label().to_owned(), |held| held.title.clone()),
            None => design.label().to_owned(),
        };
        let name = text::file_name(&title);
        let name = match package {
            Package::Folder => name,
            Package::Zip => format!("{name}.zip"),
            Package::Html => format!("{name}.html"),
        };
        let picked = cx.prompt_for_new_path(&project.path, Some(&name));
        cx.spawn_in(window, async move |this, cx| {
            let Ok(Ok(Some(to))) = picked.await else {
                return;
            };
            let result = cx
                .background_executor()
                .spawn(async move { design.export(&dir, artboard.as_deref(), &to, package) })
                .await;
            let _ = this.update_in(cx, |this, window, cx| match result {
                Err(error) => this.show_error(
                    "Cannot export design".into(),
                    format!("{error:#}"),
                    window,
                    cx,
                ),
                // A standalone page that still points at files beside it.
                Ok(left) if !left.is_empty() => this.show_error(
                    "Some files were not written into the page".into(),
                    format!(
                        "These are not in the artboard's folder, and stay as links: {}",
                        left.join(", ")
                    ),
                    window,
                    cx,
                ),
                Ok(_) => {}
            });
        })
        .detach();
    }
}

impl Cydonia {
    /// Write table `entry` as an `.xlsx` where the person picks, in the order
    /// it is sorted in on screen. A failure is said in the window's error
    /// dialog.
    pub(crate) fn export_table(
        &mut self,
        entry: Entry,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let workspace = self.workspace.read(cx);
        let Some(project) = workspace.project(entry.project) else {
            return;
        };
        let Some(table) = workspace.table_entity(&entry).map(|table| table.read(cx)) else {
            return;
        };
        let name = format!("{}.xlsx", text::file_name(&table.record.name));
        let picked = cx.prompt_for_new_path(&project.path, Some(&name));
        cx.spawn_in(window, async move |this, cx| {
            let Ok(Ok(Some(to))) = picked.await else {
                return;
            };
            let _ = this.update(cx, |this, cx| {
                this.workspace
                    .update(cx, |workspace, cx| workspace.export_table(&entry, to, cx));
            });
        })
        .detach();
    }
}

impl Cydonia {
    /// The view a pane has design `entry` open in.
    fn design_view_of(&self, entry: &Entry, cx: &App) -> Option<Entity<DesignView>> {
        self.leaves
            .iter()
            .filter_map(|leaf| leaf.read(cx).design_shown(cx))
            .find(|view| view.read(cx).entry == *entry)
    }

    /// The view a pane has film `entry` open in.
    pub(crate) fn film_view_of(&self, entry: &Entry, cx: &App) -> Option<Entity<FilmView>> {
        self.leaves
            .iter()
            .filter_map(|leaf| leaf.read(cx).film_shown(cx))
            .find(|view| view.read(cx).entry == *entry)
    }

    /// Write design `entry`, or its artboard `artboard`, rendered as
    /// `format` — see [`DesignView::export_rendered`] — from the pane that has
    /// it open.
    fn export_design_rendered(
        &mut self,
        entry: Entry,
        artboard: Option<String>,
        format: Rendered,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(view) = self.design_view_of(&entry, cx) {
            view.update(cx, |view, cx| {
                view.export_rendered(artboard, format, window, cx)
            });
        }
    }
}

/// The Export submenu over design `entry`, or its artboard `artboard` alone,
/// for a view that reaches the window through `reach`. `rendered` is offered
/// where the view has the design open to render it from, at its viewport.
pub(crate) fn export_rows<V: 'static>(
    entry: Entry,
    artboard: Option<String>,
    rendered: Option<(Viewport, ExportRendered<V>)>,
    reach: fn(&mut V, Entry, Option<String>, Package, &mut Window, &mut Context<V>),
) -> (Item, menu::Act<V>) {
    let mut rows: Vec<(Item, menu::Act<V>)> = [
        ("Folder…", Package::Folder),
        ("ZIP…", Package::Zip),
        ("HTML file…", Package::Html),
    ]
    .into_iter()
    .map(|(label, package)| {
        let (entry, artboard) = (entry.clone(), artboard.clone());
        menu::row::<V>(Item::action(label), move |this, window, cx| {
            reach(this, entry.clone(), artboard.clone(), package, window, cx)
        })
    })
    .collect();
    if let Some((viewport, rendered)) = rendered {
        rows.extend(Rendered::offered(viewport).iter().map(|&format| {
            let (entry, artboard) = (entry.clone(), artboard.clone());
            menu::row::<V>(
                Item::action(format!("{}…", format.name())),
                move |this, window, cx| {
                    rendered(this, entry.clone(), artboard.clone(), format, window, cx)
                },
            )
        }));
    }
    menu::submenu("Export", icons::arrows::Download, rows)
}

/// An export rendered from the open design, for the view the Export submenu
/// is in.
pub(crate) type ExportRendered<V> =
    fn(&mut V, Entry, Option<String>, Rendered, &mut Window, &mut Context<V>);

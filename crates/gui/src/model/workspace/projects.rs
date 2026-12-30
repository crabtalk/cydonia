//! The projects on the rail: opening, ordering, closing, and the watch
//! each one carries. Which projects are open is the runtime's: opening and
//! closing one are `projects` calls, and the rail follows their events.
//!
//! A continuation of [`Workspace`]'s one `impl`, which is why it opens on
//! `use super::*`: these methods work on the same struct and reach the same
//! names as the rest of it.
use super::*;
use artifact::kind::Kind;
use cupola::client::host::HostId;
use cydonia_server::remote::Snapshot;
use protocol::{article, board, canvas, design, film, project, projects, sessions, terminals};
use runtime::{
    answer::{Answer, Response},
    welcome,
};

impl Workspace {
    /// The projects on the rail the desktop keeps, in the order the sidebar
    /// lists them: see [`ProjectIds::kept`].
    pub(super) fn paths(&self) -> Vec<PathBuf> {
        self.projects
            .iter()
            .filter_map(|open| Some(self.ids.kept(open.id)?.to_path_buf()))
            .collect()
    }

    /// Follow the projects the runtime opens and closes, and the sessions it
    /// starts, between the workspace's own calls — those the MCP tools ask
    /// for — and run the terminals and make the article edits it asks this
    /// window for.
    pub(super) fn follow_runtime(&self, cx: &mut Context<Self>) {
        self.serve_editors(cx);
        let workspace = cx.weak_entity();
        Host::on_projects(cx, move |cx| {
            let _ = workspace.update(cx, |workspace, cx| workspace.take_events(cx));
        });
        let mut asks = Host::serve::<terminals::Service>(cx);
        cx.spawn(async move |workspace, cx| {
            while let Some((machine, request, reply)) = asks.next().await {
                let answer = workspace.update(cx, |workspace, cx| match request {
                    terminals::Request::start { session, launch } => {
                        workspace.run_terminal(
                            SessionId {
                                machine,
                                id: session,
                            },
                            launch,
                            cx,
                        );
                        terminals::Response::start(())
                    }
                    terminals::Request::Snapshot => terminals::Response::Snapshot(()),
                });
                let Ok(answer) = answer else {
                    return;
                };
                let _ = reply.send(Ok(answer));
            }
        })
        .detach();
    }

    /// Put a project on the rail, or bring forward one already there.
    ///
    /// Whatever sessions it has on disk come back with it, and no more than
    /// that: a session is opened where one is asked for.
    pub fn open_project(&mut self, path: PathBuf, cx: &mut Context<Self>) {
        self.open_project_on(Machine::Local, path, cx);
    }

    /// [`Self::open_project`] on `machine`. A project on a connected machine
    /// is brought forward once its machine says it opened.
    pub fn open_project_on(&mut self, machine: Machine, path: PathBuf, cx: &mut Context<Self>) {
        let id = self.ids.intern(machine, &path);
        if let Some(ix) = self.project_ix(id) {
            self.select_project(ix, cx);
            return;
        }
        self.call(machine, projects::Request::open_project { path }, cx)
            .answered(self, cx, move |this, _, cx| {
                if let Some(ix) = this.project_ix(id) {
                    this.select_project(ix, cx);
                }
            })
            .detach();
    }

    /// Open the welcome project at `welcome`, where there is one, and the
    /// projects at `paths`.
    pub(super) fn reopen(
        &mut self,
        welcome: Option<PathBuf>,
        paths: Vec<PathBuf>,
        cx: &mut Context<Self>,
    ) {
        if let Some(path) = welcome {
            Host::call(cx, Machine::Local, projects::Request::open_welcome { path }).detach();
        }
        for path in paths {
            Host::call(cx, Machine::Local, projects::Request::open_project { path }).detach();
        }
        self.take_events(cx);
    }

    /// Make call `request` on `machine`, then apply the events it, and
    /// every call before it, made: on this machine at once, on a connected
    /// one as they arrive.
    pub(crate) fn call<R: Answer + 'static>(
        &mut self,
        machine: Machine,
        request: R,
        cx: &mut Context<Self>,
    ) -> Task<Response<R>> {
        let answer = Host::call(cx, machine, request);
        self.take_events(cx);
        answer
    }

    /// Apply the connected machines' snapshots, then the agents each machine
    /// announced and the projects', tables',
    /// articles', boards', canvases', designs' and films' events and the sends every
    /// machine made since the last take.
    pub(crate) fn take_events(&mut self, cx: &mut Context<Self>) {
        Host::flush(cx);
        for (id, snapshot) in Host::take_snapshots(cx) {
            self.apply_snapshot(id, *snapshot, cx);
        }
        for (machine, roster) in Host::take_agents(cx) {
            self.apply_roster(machine, roster, cx);
        }
        for (machine, event) in Host::take_projects(cx) {
            self.apply_project(machine, event, cx);
        }
        for (machine, event) in Host::take_tables(cx) {
            self.apply_table(machine, event, cx);
        }
        for (machine, event) in Host::take_articles(cx) {
            self.apply_article(machine, event, cx);
        }
        for (machine, event) in Host::take_boards(cx) {
            self.apply_board(machine, event, cx);
        }
        for (machine, event) in Host::take_canvases(cx) {
            self.apply_canvas(machine, event, cx);
        }
        for (machine, event) in Host::take_designs(cx) {
            self.apply_design(machine, event, cx);
        }
        for (machine, event) in Host::take_films(cx) {
            self.apply_film(machine, event, cx);
        }
        for (machine, event) in Host::take_apps(cx) {
            self.apply_app(machine, event, cx);
        }
        for (id, content) in Host::take_sent(cx) {
            self.sent(id, &content, cx);
        }
        for id in Host::take_released(cx) {
            self.drop_session(id, cx);
        }
        for id in Host::take_dropped(cx) {
            let machine = Machine::Saved(id);
            self.rosters.remove(&machine);
            for ix in (0..self.projects.len()).rev() {
                if self.projects[ix].machine == machine {
                    self.drop_project(ix, cx);
                }
            }
        }
        if Host::take_reach_changed(cx) {
            cx.notify();
        }
        self.land_on_welcome(cx);
    }

    /// Take machine `id` as `snapshot` holds it, in place of all held of it
    /// before: its agents and its projects, and their sessions, articles, boards, canvases,
    /// designs, films and tables.
    fn apply_snapshot(&mut self, id: HostId, snapshot: Snapshot, cx: &mut Context<Self>) {
        let machine = Machine::Saved(id);
        self.apply_roster(machine, snapshot.agents, cx);
        let open: Vec<ProjectId> = snapshot
            .projects
            .iter()
            .map(|project| self.ids.intern(machine, &project.path))
            .collect();
        let gone: Vec<usize> = (0..self.projects.len())
            .rev()
            .filter(|ix| {
                self.projects[*ix].machine == machine && !open.contains(&self.projects[*ix].id)
            })
            .collect();
        for ix in gone {
            self.drop_project(ix, cx);
        }
        for project in snapshot.projects {
            self.apply_project(machine, project::Event::Opened(project), cx);
        }
        let held = Host::sessions_of(cx, id);
        for ix in 0..self.projects.len() {
            if self.projects[ix].machine != machine {
                continue;
            }
            let path = self.projects[ix].path.clone();
            self.projects[ix]
                .sessions
                .retain(|session| held.iter().any(|(id, _)| *id == session.id.id));
            for (session, _) in held.iter().filter(|(_, cwd)| *cwd == path) {
                self.hold_session(
                    ix,
                    SessionId {
                        machine,
                        id: *session,
                    },
                    cx,
                );
            }
            let project = self.projects[ix].id;
            self.reload_tables(project, cx).detach();
        }
        for shelf in snapshot.articles {
            self.apply_article(machine, article::Event::Listed(shelf), cx);
        }
        for shelf in snapshot.boards {
            self.apply_board(machine, board::Event::Listed(shelf), cx);
        }
        for shelf in snapshot.canvases {
            self.apply_canvas(machine, canvas::Event::Listed(shelf), cx);
        }
        for shelf in snapshot.designs {
            self.apply_design(machine, design::Event::Listed(shelf), cx);
        }
        for shelf in snapshot.films {
            self.apply_film(machine, film::Event::Listed(shelf), cx);
        }
        cx.notify();
    }

    /// Let go of `session`, which its machine no longer holds.
    fn drop_session(&mut self, session: SessionId, cx: &mut Context<Self>) {
        let Some(ix) = self.project_of(session) else {
            return;
        };
        let project = &mut self.projects[ix];
        project.sessions.retain(|held| held.id != session);
        if project.active == Some(session.id) {
            project.active = None;
        }
        cx.notify();
    }

    /// Open the welcome project's landing article in a tab of its own, once
    /// the project has opened.
    fn land_on_welcome(&mut self, cx: &mut Context<Self>) {
        let Some(id) = self.welcome else {
            return;
        };
        let Some(ix) = self.project_ix(id) else {
            return;
        };
        self.welcome = None;
        let landing = welcome::landing();
        self.last.insert(
            id,
            state::Entry {
                kind: Kind::Article,
                id: landing.clone(),
            },
        );
        self.open_tab(Member::new(id, Kind::Article, landing), Opening::Kept, cx);
        self.select_project(ix, cx);
    }

    fn apply_project(&mut self, machine: Machine, event: project::Event, cx: &mut Context<Self>) {
        match event {
            project::Event::Opened(project) => {
                let id = self.ids.intern(machine, &project.path);
                if self.project_ix(id).is_some() {
                    return;
                }
                self.projects.push(Project::new(id, machine, project));
                self.list_tables(id, cx);
                cx.notify();
            }
            project::Event::Closed(path) => {
                let id = self.ids.intern(machine, &path);
                if let Some(ix) = self.project_ix(id) {
                    self.drop_project(ix, cx);
                }
            }
            project::Event::Relabelled(relabel) => self.write_relabel(machine, &relabel, cx),
            project::Event::SessionHeld { project, session } => {
                let project = self.ids.intern(machine, &project);
                let Some(ix) = self.project_ix(project) else {
                    return;
                };
                self.hold_session(
                    ix,
                    SessionId {
                        machine,
                        id: session,
                    },
                    cx,
                );
            }
            project::Event::Changed { project, paths } => {
                let project = self.ids.intern(machine, &project);
                self.reload_changed_project(project, Some(&paths), cx);
            }
            project::Event::Found { .. } | project::Event::Usage { .. } => {}
        }
    }

    pub fn select_project(&mut self, ix: usize, cx: &mut Context<Self>) {
        if ix >= self.projects.len() {
            return;
        }
        self.active = Some(ix);
        self.open_last_entry(cx);
        self.prune_archived(cx);
        self.save();
        cx.notify();
    }

    pub fn toggle_project(&mut self, ix: usize, cx: &mut Context<Self>) {
        let Some(project) = self.projects.get_mut(ix) else {
            return;
        };
        project.expanded = !project.expanded;
        self.save();
        cx.notify();
    }

    /// Carry a project to another place in the list. `active` follows the
    /// project it points at rather than the index it sits on: which one is in
    /// front has nothing to do with what order they are listed in.
    pub fn move_project(&mut self, project: ProjectId, to: usize, cx: &mut Context<Self>) {
        let Some(from) = self.project_ix(project) else {
            return;
        };
        if from == to || to >= self.projects.len() {
            return;
        }
        let project = self.projects.remove(from);
        self.projects.insert(to, project);
        self.active = self.active.map(|at| match at {
            at if at == from => to,
            at if from < to && (from..=to).contains(&at) => at - 1,
            at if to < from && (to..=from).contains(&at) => at + 1,
            at => at,
        });
        self.save();
        cx.notify();
    }

    /// The id of the project at `path`, open or not. A path from outside the
    /// app becomes an id here.
    pub fn intern(&mut self, machine: Machine, path: &Path) -> ProjectId {
        self.ids.intern(machine, path)
    }

    /// The path `project` is written under.
    pub fn path_of(&self, project: ProjectId) -> &Path {
        self.ids.path(project)
    }

    /// The machine `project` is on.
    pub fn machine_of(&self, project: ProjectId) -> Machine {
        self.ids.machine(project)
    }

    /// Where the open project `project` is listed. Nothing where it is shut.
    pub fn project_ix(&self, project: ProjectId) -> Option<usize> {
        self.projects.iter().position(|open| open.id == project)
    }

    /// The open project `project`. Nothing where it is shut.
    pub fn project(&self, project: ProjectId) -> Option<&Project> {
        self.projects.iter().find(|open| open.id == project)
    }

    /// Close the project listed at `ix`.
    pub fn close_project(&mut self, ix: usize, cx: &mut Context<Self>) {
        let Some((machine, path)) = self
            .projects
            .get(ix)
            .map(|open| (open.machine, open.path.clone()))
        else {
            return;
        };
        self.call(machine, projects::Request::close_project { path }, cx)
            .detach();
    }

    /// Drop the project the runtime closed: its sessions go with it, and each
    /// session's shutdown sender goes with that — the agent processes die
    /// here.
    fn drop_project(&mut self, ix: usize, cx: &mut Context<Self>) {
        let id = self.projects[ix].id;
        let gone: Vec<_> = self
            .tab_strip()
            .into_iter()
            .filter(|member| member.project() == Some(&id))
            .collect();
        self.drop_tabs(&gone, cx);
        self.projects.remove(ix);
        self.active = self.active.and_then(|active| {
            let next = if active > ix { active - 1 } else { active };
            (!self.projects.is_empty()).then(|| next.min(self.projects.len() - 1))
        });
        self.open_last_entry(cx);
        self.prune_archived(cx);
        self.save();
        cx.notify();
    }

    /// Put the project in front back where it was left — the entry it was last
    /// showing, of whichever kind. Nothing is connected by it: a session opened
    /// this way stays idle until something is sent to it.
    ///
    /// The remembered entry is found by its own identity rather than by
    /// position, because a sibling added or removed between launches shifts
    /// every index after it.
    pub(super) fn open_last_entry(&mut self, cx: &mut Context<Self>) {
        let Some(ix) = self.active else {
            return;
        };
        let Some(entry) = self
            .projects
            .get(ix)
            .and_then(|open| self.last.get(&open.id))
        else {
            return;
        };
        let (kind, id) = (entry.kind, entry.id.clone());
        let Some(project) = self.projects.get_mut(ix) else {
            return;
        };
        let showing = project.stored(kind, &id, cx);
        let at = showing.as_ref().and_then(|showing| project.ix_of(showing));
        match kind {
            Kind::Session => {
                project.active = match showing {
                    Some(Showing::Session(id)) => Some(id.id),
                    _ => None,
                };
            }
            Kind::Board => project.board = at,
            Kind::Article => {
                project.article = at;
                if let Some(at) = project.article {
                    project.articles[at].open(cx);
                }
            }
            Kind::Table => {
                project.table = at;
                if let Some(ix) = at {
                    project.load_table(ix, cx);
                }
            }
            Kind::Canvas => project.canvas = at,
            Kind::Design => project.design = at,
            Kind::Film => project.film = at,
            Kind::App => {}
        }
        // Landing back in a session is being in front of it — see
        // [`Self::wake_session`]. Landing in an article or a board is not, and
        // starts nothing.
        let woken = self
            .projects
            .get(ix)
            .filter(|_| matches!(kind, Kind::Session))
            .and_then(|open| {
                Some(SessionId {
                    machine: open.machine,
                    id: open.active?,
                })
            });
        if let Some(id) = woken {
            self.wake_session(id, cx);
        }
        cx.notify();
    }

    /// What the active project was last showing, by kind. What the window puts
    /// its pane on when it lands here — [`Self::open_last_entry`] opens the
    /// entry, and this is how the view learns which one of the four it was.
    pub fn landing(&self) -> Option<Kind> {
        let open = self.active_project()?;
        self.last.get(&open.id).map(|entry| entry.kind)
    }

    /// The active project, and the entry it was last showing.
    pub fn landed(&self) -> Option<(ProjectId, &state::Entry)> {
        let open = self.active_project()?;
        Some((open.id, self.last.get(&open.id)?))
    }

    /// Remember the entry a project is now showing, so the next launch lands on
    /// it. Every way of opening one arrives here.
    pub(super) fn remember(
        &mut self,
        project: usize,
        kind: Kind,
        id: String,
        cx: &mut Context<Self>,
    ) {
        self.note_landing(project, kind, id, cx);
    }

    /// The same, for something that touched an entry without being asked to
    /// open it — sending into a session is the case, and it must not take the
    /// window out of the arrangement the session is a pane of.
    pub(super) fn note_landing(
        &mut self,
        project: usize,
        kind: Kind,
        id: String,
        cx: &mut Context<Self>,
    ) {
        let Some(open) = self.projects.get(project) else {
            return;
        };
        self.last.insert(open.id, state::Entry { kind, id });
        self.prune_archived(cx);
        self.save();
    }

    /// Every archive passes through here, an agent's read back off disk
    /// included.
    pub(super) fn prune_archived(&mut self, cx: &mut Context<Self>) {
        self.prune_archived_for(self.landing(), cx);
        self.drop_archived_from_spaces(cx);
    }

    pub(super) fn prune_archived_for(&mut self, kind: Option<Kind>, cx: &mut Context<Self>) {
        for (ix, project) in self.projects.iter_mut().enumerate() {
            let active = self.active == Some(ix);
            for held in &project.sessions {
                if !(active && kind == Some(Kind::Session) && project.active == Some(held.id.id)) {
                    let request = sessions::Request::unload_history {
                        session: held.id.id,
                        saving: held.chat.read(cx).draft_save.is_some(),
                    };
                    Host::call(cx, held.id.machine, request).detach();
                }
            }
            for (at, article) in project.articles.iter_mut().enumerate() {
                if !(active && kind == Some(Kind::Article) && project.article == Some(at)) {
                    article.unload(cx);
                }
            }
        }
    }

    pub fn active_project(&self) -> Option<&Project> {
        self.active.and_then(|ix| self.projects.get(ix))
    }

    // ── re-reading ───────────────────────────────────────────────────

    /// Re-read one project off disk and reconcile it.
    pub fn reload_project(&mut self, project: ProjectId, cx: &mut Context<Self>) {
        self.reload_changed_project(project, None, cx);
    }

    /// Re-read what `paths` name of what the window reads itself in one
    /// project, as [`project::Event::Changed`] lists them, and reconcile it;
    /// everything for `None`.
    fn reload_changed_project(
        &mut self,
        project: ProjectId,
        paths: Option<&[PathBuf]>,
        cx: &mut Context<Self>,
    ) {
        let Some(ix) = self.project_ix(project) else {
            return;
        };
        let before: Vec<_> = self.projects[ix].entries(cx).collect();
        let tables = match paths {
            Some(paths) => crate::model::project::tables_touched(paths),
            None => {
                let shown = self.shown_pages();
                self.projects[ix].reload(&shown, cx);
                true
            }
        };
        let moved = match tables {
            true => self.reload_tables(project, cx),
            false => Task::ready(false),
        };
        moved
            .answered(self, cx, move |this, moved, cx| {
                if moved {
                    cx.emit(Reloaded);
                }
                this.prune_archived(cx);
                // An entry deleted from under a space leaves a member naming
                // a number nothing answers to.
                this.prune_spaces(cx);
                let after = this
                    .project(project)
                    .map(|open| open.entries(cx).collect::<Vec<_>>());
                if after.is_none_or(|after| before != after) {
                    cx.notify();
                }
            })
            .detach();
    }

    /// Re-read every open project: the backstop under the watch.
    ///
    /// Coming back to the window is where a missed event costs the most, and
    /// it is the one moment we can be sure of catching. A file moved in from
    /// outside the tree, a network mount the platform reports nothing for, an
    /// event dropped while the queue overflowed — none of those reach the
    /// watch, and all of them are corrected here.
    pub fn reload_projects(&mut self, cx: &mut Context<Self>) {
        let ids: Vec<_> = self.projects.iter().map(|project| project.id).collect();
        for project in ids {
            self.reload_changed_project(project, None, cx);
        }
    }
}

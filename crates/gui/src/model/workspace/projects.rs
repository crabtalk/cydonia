//! The projects on the rail: opening, ordering, closing, and the watch
//! each one carries. Which projects are open is the runtime's: opening and
//! closing one are `projects` calls, and the rail follows their events.
//!
//! A continuation of [`Workspace`]'s one `impl`, which is why it opens on
//! `use super::*`: these methods work on the same struct and reach the same
//! names as the rest of it.
use super::*;
use crate::model::{host::Host, project::HeldSession};
use artifact::kind::Kind;
use protocol::{project, terminals};
use runtime::Runtime;

impl Workspace {
    /// The projects on the rail, in the order the sidebar lists them.
    pub(super) fn paths(&self) -> Vec<PathBuf> {
        self.projects.iter().map(|open| open.path.clone()).collect()
    }

    /// Follow the projects the runtime opens and closes, and the sessions it
    /// starts, between the workspace's own calls — those the MCP tools ask
    /// for — and run the terminals it asks this window for.
    pub(super) fn follow_runtime(&self, cx: &mut Context<Self>) {
        let workspace = cx.weak_entity();
        Host::on_projects(cx, move |cx| {
            let _ = workspace.update(cx, |workspace, cx| workspace.run_projects(cx, |_| ()));
        });
        let mut asks = Host::serve::<terminals::Service>(cx);
        cx.spawn(async move |workspace, cx| {
            while let Some((request, reply)) = asks.next().await {
                let answer = workspace.update(cx, |workspace, cx| match request {
                    terminals::Request::start { session, launch } => {
                        workspace.run_terminal(session, launch, cx);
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
        let id = self.ids.intern(&path);
        if self.project_ix(id).is_none() {
            self.run_projects(cx, |runtime| runtime.open_project(path));
        }
        if let Some(ix) = self.project_ix(id) {
            self.select_project(ix, cx);
        }
    }

    /// Run `f` on the runtime, then apply the projects', tables', boards',
    /// canvases' and designs' events and the sends it, and every call before
    /// it, made.
    pub(crate) fn run_projects<T>(
        &mut self,
        cx: &mut Context<Self>,
        f: impl FnOnce(&mut Runtime) -> T,
    ) -> T {
        let value = Host::run(cx, f);
        for event in Host::take_projects(cx) {
            self.apply_project(event, cx);
        }
        for event in Host::take_tables(cx) {
            self.apply_table(event, cx);
        }
        for event in Host::take_boards(cx) {
            self.apply_board(event, cx);
        }
        for event in Host::take_canvases(cx) {
            self.apply_canvas(event, cx);
        }
        for event in Host::take_designs(cx) {
            self.apply_design(event, cx);
        }
        for (id, content) in Host::take_sent(cx) {
            self.sent(id, &content, cx);
        }
        value
    }

    fn apply_project(&mut self, event: project::Event, cx: &mut Context<Self>) {
        match event {
            project::Event::Opened(project) => {
                let id = self.ids.intern(&project.path);
                if self.project_ix(id).is_some() {
                    return;
                }
                let store = cx.global::<Host>().runtime.store(&project.path);
                self.projects.push(Project::new(id, project, store, cx));
                let ix = self.projects.len() - 1;
                self.restore_sessions(ix, cx);
                self.watch_project(ix, cx);
                cx.notify();
            }
            project::Event::Closed(path) => {
                let id = self.ids.intern(&path);
                if let Some(ix) = self.project_ix(id) {
                    self.drop_project(ix, cx);
                }
            }
            project::Event::Labelled {
                project,
                kind,
                id,
                labels,
            } => {
                let showing = match kind {
                    Kind::Article => Showing::Article(id),
                    Kind::Session
                    | Kind::Board
                    | Kind::Canvas
                    | Kind::Design
                    | Kind::Table
                    | Kind::App => return,
                };
                let project = self.ids.intern(&project);
                if let Some(ix) = self.project_ix(project) {
                    self.write_labels(ix, &showing, labels, cx);
                }
            }
            project::Event::Relabelled(relabel) => self.write_relabel(&relabel, cx),
            project::Event::SessionStarted { project, session } => {
                let project = self.ids.intern(&project);
                if self.session_entity(session).is_some() {
                    return;
                }
                let Some(ix) = self.project_ix(project) else {
                    return;
                };
                let Some(held) = HeldSession::show(session, cx) else {
                    return;
                };
                self.projects[ix].sessions.push(held);
                self.prune_archived_for(Some(Kind::Session), cx);
                cx.notify();
            }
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
    pub fn intern(&mut self, path: &Path) -> ProjectId {
        self.ids.intern(path)
    }

    /// The path `project` is written under.
    pub fn path_of(&self, project: ProjectId) -> &Path {
        self.ids.path(project)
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
        let Some(path) = self.projects.get(ix).map(|open| open.path.clone()) else {
            return;
        };
        self.run_projects(cx, |runtime| runtime.close_project(path));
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
                    Some(Showing::Session(id)) => Some(id),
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
            Kind::App => {}
        }
        // Landing back in a session is being in front of it — see
        // [`Self::wake_session`]. Landing in an article or a board is not, and
        // starts nothing.
        let woken = self
            .projects
            .get(ix)
            .filter(|_| matches!(kind, Kind::Session))
            .and_then(|open| open.active);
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
                if !(active && kind == Some(Kind::Session) && project.active == Some(held.id)) {
                    let (id, saving) = (held.id, held.chat.read(cx).draft_save.is_some());
                    crate::model::host::Host::run(cx, |runtime| runtime.unload_history(id, saving));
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

    // ── watching ─────────────────────────────────────────────────────

    /// Put a watch on the project at `ix`, so what an agent writes into it
    /// shows up without anyone asking for it. Every way of opening a project
    /// arrives here, and closing one drops the watch with the project.
    pub(super) fn watch_project(&mut self, ix: usize, cx: &mut Context<Self>) {
        let Some((path, id)) = self
            .projects
            .get(ix)
            .map(|open| (open.path.clone(), open.id))
        else {
            return;
        };
        let watch = Watch::open(path, id, cx);
        if let Some(project) = self.projects.get_mut(ix) {
            project.watch = Some(watch);
        }
    }

    /// Re-read one project off disk and reconcile it. Addressed by id rather
    /// than by index because the watch that calls this outlives any index it
    /// could have been armed with — the rail is reorderable, and closing a
    /// project shifts every one after it.
    pub fn reload_project(&mut self, project: ProjectId, cx: &mut Context<Self>) {
        self.reload_changed_project(project, None, cx);
    }

    pub fn reload_changed_project(
        &mut self,
        project: ProjectId,
        paths: Option<&[PathBuf]>,
        cx: &mut Context<Self>,
    ) {
        let Some(ix) = self.project_ix(project) else {
            return;
        };
        let before: Vec<_> = self.projects[ix].entries(cx).collect();
        let shown = self.shown_designs();
        if self.projects[ix].reload(paths, &shown, cx) {
            cx.emit(Reloaded);
        }
        self.prune_archived(cx);
        // An entry deleted from under a space leaves a member naming a
        // number nothing answers to.
        self.prune_spaces(cx);
        if before != self.projects[ix].entries(cx).collect::<Vec<_>>() {
            cx.notify();
        }
    }

    /// Re-read every open project: the backstop under the watch.
    ///
    /// Coming back to the window is where a missed event costs the most, and
    /// it is the one moment we can be sure of catching. A file moved in from
    /// outside the tree, a network mount the platform reports nothing for, an
    /// event dropped while the queue overflowed — none of those reach the
    /// watch, and all of them are corrected here.
    pub fn reload_projects(&mut self, cx: &mut Context<Self>) {
        let before: Vec<_> = self
            .projects
            .iter()
            .flat_map(|project| project.entries(cx))
            .collect();
        let mut moved = false;
        let shown = self.shown_designs();
        for ix in 0..self.projects.len() {
            moved |= self.projects[ix].reload(None, &shown, cx);
        }
        if moved {
            cx.emit(Reloaded);
        }
        if before
            != self
                .projects
                .iter()
                .flat_map(|project| project.entries(cx))
                .collect::<Vec<_>>()
        {
            cx.notify();
        }
    }
}

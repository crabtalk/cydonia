//! The agent identities each machine keeps, as the workspace shows them, and the sessions started as one.

use super::*;
use artifact::session::mode::Mode;
use protocol::{
    agent::{Identity, Roster},
    agents, projects,
    session::State,
    sessions,
};

impl Workspace {
    /// The agents `machine` keeps; none for one not connected yet.
    pub fn roster(&self, machine: Machine) -> &Roster {
        static NONE: Roster = Roster {
            identities: Vec::new(),
            programs: Vec::new(),
            teams: Vec::new(),
        };
        self.rosters.get(&machine).unwrap_or(&NONE)
    }

    /// Hold `roster` as what `machine` keeps.
    pub(super) fn apply_roster(
        &mut self,
        machine: Machine,
        roster: Roster,
        cx: &mut Context<Self>,
    ) {
        self.rosters.insert(machine, roster);
        self.load_registry_icons(cx);
        cx.notify();
    }

    /// The identity with this id this machine keeps. Nothing for an id no
    /// identity holds: an orphaned session's.
    pub fn identity(&self, id: &str) -> Option<&Identity> {
        self.identity_on(Machine::Local, id)
    }

    /// The identity with this id `machine` keeps.
    pub fn identity_on(&self, machine: Machine, id: &str) -> Option<&Identity> {
        self.roster(machine).identity(id)
    }

    /// The identities this machine keeps, as [`Self::listed_on`] lists them.
    pub fn listed_identities(&self) -> Vec<&Identity> {
        self.listed_on(Machine::Local)
    }

    /// The identities `machine` keeps: those the sidebar ranks first, then the
    /// rest by name.
    pub fn listed_on(&self, machine: Machine) -> Vec<&Identity> {
        let mut identities: Vec<_> = self.roster(machine).identities.iter().collect();
        identities.sort_by_cached_key(|identity| {
            match self.agent_order.iter().position(|id| *id == identity.id) {
                Some(rank) => (rank, String::new()),
                None => (usize::MAX, identity.name.to_lowercase()),
            }
        });
        identities
    }

    /// Every identity held, each with its machine: this one's as listed, then
    /// the connected ones' by name.
    pub fn every_identity(&self) -> Vec<(Machine, &Identity)> {
        let mut there: Vec<_> = self
            .rosters
            .iter()
            .filter(|(machine, _)| **machine != Machine::Local)
            .flat_map(|(machine, roster)| {
                roster
                    .identities
                    .iter()
                    .map(|identity| (*machine, identity))
            })
            .collect();
        there.sort_by_cached_key(|(_, identity)| identity.name.to_lowercase());
        self.listed_identities()
            .into_iter()
            .map(|identity| (Machine::Local, identity))
            .chain(there)
            .collect()
    }

    /// The agent a new session starts as: the agent of the session in front,
    /// else the first in [`Self::listed_identities`] whose workspace is the
    /// project in front, else the agent of the most recently used session,
    /// else the first listed. A session with no agent, or whose agent is gone,
    /// names none.
    pub fn session_identity(&self, cx: &App) -> Option<&Identity> {
        let held = |chat: &ChatSession| chat.identity.as_deref().and_then(|id| self.identity(id));
        self.active_session(cx)
            .and_then(held)
            .or_else(|| {
                let home = &self.active_project()?.path;
                self.listed_identities()
                    .into_iter()
                    .find(|identity| identity.workspace == *home)
            })
            .or_else(|| {
                self.projects
                    .iter()
                    .flat_map(|project| project.chats(cx))
                    .filter(|chat| held(chat).is_some())
                    .max_by_key(|chat| chat.touched())
                    .and_then(held)
            })
            .or_else(|| self.listed_identities().first().copied())
    }

    /// The agent a new session over `home`'s work starts as: the first in
    /// [`Self::listed_identities`] whose workspace is `home`, else
    /// [`Self::session_identity`].
    pub fn identity_for(&self, home: &Path, cx: &App) -> Option<&Identity> {
        self.listed_identities()
            .into_iter()
            .find(|identity| identity.workspace == home)
            .or_else(|| self.session_identity(cx))
    }

    /// The open projects no agent of their machine works in, in the sidebar's
    /// order.
    pub fn agentless_projects(&self) -> Vec<(Machine, PathBuf)> {
        self.projects
            .iter()
            .filter(|open| {
                !self
                    .roster(open.machine)
                    .identities
                    .iter()
                    .any(|identity| identity.workspace == open.path)
            })
            .map(|open| (open.machine, open.path.clone()))
            .collect()
    }

    /// The registry's mark for the program `identity`, which `machine` keeps,
    /// runs.
    pub fn identity_icon(&self, machine: Machine, identity: &Identity) -> Option<Icon> {
        match machine {
            Machine::Local => self
                .roster(machine)
                .program(&identity.acp)
                .and_then(|entry| self.agent_icon(&entry.name)),
            Machine::Saved(_) => self.registry_icon(&identity.acp),
        }
    }

    /// Start a session as the identity with this id on `machine`, in front
    /// of its workspace's project, opening the project where it is shut, once
    /// its machine says it opened. Nothing where the identity is gone, its
    /// program is not installed, or sessions are off.
    pub fn new_session_as(
        &mut self,
        machine: Machine,
        identity: &str,
        seed: Option<String>,
        explicit: Option<Mode>,
        front: bool,
        cx: &mut Context<Self>,
    ) -> Task<Option<SessionId>> {
        if !self.settings.features.sessions {
            return Task::ready(None);
        }
        let workspace = self
            .identity_on(machine, identity)
            .map(|identity| identity.workspace.clone());
        let Some(workspace) = workspace else {
            return Task::ready(None);
        };
        let project = self.ids.intern(machine, &workspace);
        let opened = match self.project_ix(project) {
            Some(ix) => {
                if front {
                    self.select_project(ix, cx);
                }
                Task::ready(())
            }
            None => {
                let open = projects::Request::open_project { path: workspace };
                self.call(machine, open, cx)
                    .answered(self, cx, |_, _, _| ())
            }
        };
        let identity = identity.to_owned();
        opened.answered_then(self, cx, move |this, (), cx| {
            let Some(ix) = this.project_ix(project) else {
                return Task::ready(None);
            };
            if front {
                this.select_project(ix, cx);
            }
            let open = sessions::Request::open_as {
                identity,
                seed,
                mode: explicit,
            };
            Host::call(cx, machine, open).answered(this, cx, move |this, opened, cx| {
                let sessions::Response::open_as(Ok(id)) = opened else {
                    return None;
                };
                this.hold_opened(project, SessionId { machine, id }, front, cx)
            })
        })
    }

    /// Have `machine` keep a new identity. Answers its id, or why it could not
    /// be kept.
    pub fn create_identity(
        &mut self,
        machine: Machine,
        identity: Identity,
        cx: &mut Context<Self>,
    ) -> Task<Result<String, String>> {
        self.call(machine, agents::Request::create { identity }, cx)
            .answered(self, cx, |_, made, _| match made {
                agents::Response::create(made) => made.map(|identity| identity.id),
                _ => unreachable!("another operation"),
            })
    }

    /// Have `machine` write `identity` over the one with its id. Answers why
    /// it could not.
    pub fn update_identity(
        &mut self,
        machine: Machine,
        identity: Identity,
        cx: &mut Context<Self>,
    ) -> Task<Result<(), String>> {
        self.call(machine, agents::Request::update { identity }, cx)
            .answered(self, cx, |_, updated, _| match updated {
                agents::Response::update(updated) => updated,
                _ => unreachable!("another operation"),
            })
    }

    /// Have `machine` remove the identity with this id. Its sessions stay in
    /// their projects, orphaned.
    pub fn remove_identity(&mut self, machine: Machine, id: &str, cx: &mut Context<Self>) {
        let remove = agents::Request::remove {
            identity: id.to_owned(),
        };
        let id = id.to_owned();
        self.call(machine, remove, cx)
            .answered(self, cx, move |this, removed, cx| {
                if machine == Machine::Local && matches!(removed, agents::Response::remove(true)) {
                    this.agent_order.retain(|agent| *agent != id);
                    this.open_agents.remove(&id);
                    this.save();
                    cx.notify();
                }
            })
            .detach();
    }

    /// Give the identity with this id this machine keeps the display name
    /// `name`. Its handle stays.
    pub fn rename_identity(&mut self, id: &str, name: String, cx: &mut Context<Self>) {
        let name = name.trim().to_owned();
        if name.is_empty() {
            return;
        }
        let rename = agents::Request::rename {
            identity: id.to_owned(),
            name,
        };
        self.call(Machine::Local, rename, cx).detach();
    }

    /// Make session `session` the identity's with this id its machine keeps:
    /// it is filed as it, and takes its choices where it runs its program.
    pub fn give_session(&mut self, session: SessionId, identity: &str, cx: &mut Context<Self>) {
        let adopt = sessions::Request::adopt {
            session: session.id,
            identity: identity.to_owned(),
        };
        self.call(session.machine, adopt, cx).detach();
        let flush = sessions::Request::flush {
            session: session.id,
        };
        self.call(session.machine, flush, cx).detach();
        cx.notify();
    }

    /// The open sessions filed as the identity with this id.
    pub fn identity_sessions<'a>(&self, id: &str, cx: &'a App) -> Vec<&'a ChatSession> {
        self.projects
            .iter()
            .flat_map(|project| project.sessions.iter())
            .map(|held| held.chat.read(cx))
            .filter(|chat| chat.identity.as_deref() == Some(id))
            .collect()
    }

    /// The identity the session `entry` shows runs as. Nothing for any other
    /// entry, or a session no identity owns.
    pub fn identity_shown(&self, entry: &Member, cx: &App) -> Option<String> {
        let (_, Showing::Session(id)) = self.showing_of(entry, cx)? else {
            return None;
        };
        self.session(id, cx)?.identity.clone()
    }

    /// The identity's latest session, the one its row stands for — see
    /// [`State::latest`].
    pub fn latest_session(&self, id: &str, cx: &App) -> Option<SessionId> {
        let sessions = self.identity_sessions(id, cx);
        let latest = State::latest(sessions.iter().map(|chat| &***chat), id)?;
        sessions
            .into_iter()
            .find(|chat| std::ptr::eq(&***chat, latest))
            .map(|chat| chat.session)
    }

    /// The session a message to the identity lands in, where it has one — see
    /// [`State::current`].
    pub fn current_session(&self, id: &str, cx: &App) -> Option<SessionId> {
        let sessions = self.identity_sessions(id, cx);
        let current = State::current(sessions.iter().map(|chat| &***chat), id)?;
        sessions
            .into_iter()
            .find(|chat| std::ptr::eq(&***chat, current))
            .map(|chat| chat.session)
    }

    /// Send `text` to the identity as the user: in its current session, or
    /// where it has none, in a new one behind what is in front.
    pub fn message(&mut self, id: &str, text: String, cx: &mut Context<Self>) {
        match self.current_session(id, cx) {
            Some(session) => self.send(session, text, cx),
            None => {
                let gui = Some(Mode::Gui);
                self.new_session_as(Machine::Local, id, Some(text), gui, false, cx)
                    .detach();
            }
        }
    }

    /// The title of the identity's latest session, where it has one with a
    /// title.
    pub fn latest_title(&self, id: &str, cx: &App) -> Option<String> {
        let session = self.latest_session(id, cx)?;
        let title = self.session(session, cx)?.label();
        (!title.trim().is_empty()).then_some(title)
    }

    /// The identity's sessions that are not archived.
    pub fn identity_open_sessions<'a>(&self, id: &str, cx: &'a App) -> Vec<&'a ChatSession> {
        self.identity_sessions(id, cx)
            .into_iter()
            .filter(|chat| !chat.closed)
            .collect()
    }
}

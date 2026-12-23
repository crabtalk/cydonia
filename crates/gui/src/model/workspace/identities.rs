//! The agent identities the workspace holds, and the sessions started as one.

use super::*;
use artifact::session::mode::Mode;
use protocol::{projects, session::State, sessions};
use runtime::{Runtime, identity::Store as _};

impl Workspace {
    /// The identity with this id. Nothing for an id no identity holds: an
    /// orphaned session's.
    pub fn identity(&self, id: &str) -> Option<&Identity> {
        self.identities.iter().find(|identity| identity.id == id)
    }

    /// The identity with this id `machine` keeps.
    pub fn identity_on(
        &self,
        machine: Machine,
        id: &str,
        cx: &App,
    ) -> Option<protocol::agent::Identity> {
        match machine {
            Machine::Local => self.identity(id).map(Into::into),
            Machine::Saved(host) => Host::identities(cx, host)
                .iter()
                .find(|identity| identity.id == id)
                .cloned(),
        }
    }

    /// Saved identities first, then unranked identities by name.
    pub fn listed_identities(&self) -> Vec<&Identity> {
        let mut identities: Vec<_> = self.identities.iter().collect();
        identities.sort_by_cached_key(|identity| {
            match self.agent_order.iter().position(|id| *id == identity.id) {
                Some(rank) => (rank, String::new()),
                None => (usize::MAX, identity.name.to_lowercase()),
            }
        });
        identities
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

    /// The open projects no agent works in, in the sidebar's order.
    pub fn agentless_projects(&self) -> Vec<PathBuf> {
        self.projects
            .iter()
            .map(|project| &project.path)
            .filter(|path| {
                !self
                    .identities
                    .iter()
                    .any(|identity| identity.workspace == **path)
            })
            .cloned()
            .collect()
    }

    /// The registry's mark for the program `identity` runs.
    pub fn identity_icon(&self, identity: &Identity) -> Option<Icon> {
        Agent::named(&self.settings.agents, Some(&identity.acp), &identity.acp)
            .and_then(|entry| self.agent_icon(&entry.name))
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
        let workspace = match machine {
            Machine::Local => self
                .identity(identity)
                .map(|identity| identity.workspace.clone()),
            Machine::Saved(id) => Host::identities(cx, id)
                .iter()
                .find(|held| held.id == identity)
                .map(|identity| identity.workspace.clone()),
        };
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

    /// Keep a new identity. Answers its id; nothing where it could not be
    /// written.
    pub fn create_identity(
        &mut self,
        identity: Identity,
        cx: &mut Context<Self>,
    ) -> Option<String> {
        let identity = identity::Shelf::create(identity)?;
        let id = identity.id.clone();
        self.identities.push(identity);
        Host::local(cx, Runtime::reload_agents);
        cx.notify();
        Some(id)
    }

    /// Write `identity` over the one with its id, under its handle. Its
    /// sessions in the open projects are numbered by a new handle at once, the
    /// rest as their project opens. `false`, changing nothing, where the
    /// handle could not be taken.
    pub fn update_identity(&mut self, identity: Identity, cx: &mut Context<Self>) -> bool {
        let id = identity.id.clone();
        let Some(held) = self.identities.iter_mut().find(|held| held.id == id) else {
            return false;
        };
        if held.handle != identity.handle && !identity::Shelf::rename(held, &identity.handle) {
            return false;
        }
        self.edit_identity(
            &id,
            |held| {
                *held = Identity {
                    former: std::mem::take(&mut held.former),
                    ..identity
                }
            },
            cx,
        );
        cx.notify();
        true
    }

    /// Remove the identity with this id, its directory with it. Its sessions
    /// stay in their projects, orphaned.
    pub fn remove_identity(&mut self, id: &str, cx: &mut Context<Self>) {
        let Some(at) = self
            .identities
            .iter()
            .position(|identity| identity.id == id)
        else {
            return;
        };
        let identity = self.identities.remove(at);
        identity::Shelf::remove(&identity.handle);
        self.forget_agent(id);
        self.save();
        Host::local(cx, Runtime::reload_agents);
        cx.notify();
    }

    /// Give the identity with this id the display name `name`. Its handle
    /// stays.
    pub fn rename_identity(&mut self, id: &str, name: String, cx: &mut Context<Self>) {
        let name = name.trim().to_owned();
        if name.is_empty() {
            return;
        }
        self.edit_identity(id, |identity| identity.name = name, cx);
        cx.notify();
    }

    /// Make session `session` the identity's with this id: it is filed as it,
    /// and takes its choices where it runs its program.
    pub fn give_session(&mut self, session: SessionId, identity: &str, cx: &mut Context<Self>) {
        let Some(identity) = self.identity(identity).cloned() else {
            return;
        };
        let Some(chat) = self.session(session, cx) else {
            return;
        };
        let preferences = match identity.runs(&chat.entry) {
            true => identity.choices.clone(),
            false => chat.preferences.clone(),
        };
        let adopt = sessions::Request::adopt {
            session: session.id,
            identity: identity.id,
            preferences,
        };
        Host::call(cx, session.machine, adopt).detach();
        let flush = sessions::Request::flush {
            session: session.id,
        };
        Host::call(cx, session.machine, flush).detach();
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

    /// Change the identity with this id and write it back. Every session held
    /// as it on its program takes its choices from then on.
    pub(super) fn edit_identity(
        &mut self,
        id: &str,
        change: impl FnOnce(&mut Identity),
        cx: &mut Context<Self>,
    ) {
        let Some(identity) = self
            .identities
            .iter_mut()
            .find(|identity| identity.id == id)
        else {
            return;
        };
        change(identity);
        identity::Shelf::save(identity);
        let identity = identity.clone();
        Host::local(cx, Runtime::reload_agents);
        for project in self
            .projects
            .iter()
            .filter(|open| open.machine == Machine::Local)
        {
            for held in &project.sessions {
                let chat = held.chat.read(cx);
                if chat.identity.as_deref() == Some(identity.id.as_str())
                    && identity.runs(&chat.entry)
                {
                    let adopt = sessions::Request::adopt {
                        session: held.id.id,
                        identity: identity.id.clone(),
                        preferences: identity.choices.clone(),
                    };
                    Host::call(cx, Machine::Local, adopt).detach();
                }
            }
        }
    }
}

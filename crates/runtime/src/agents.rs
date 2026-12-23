//! `protocol::agents`: the agent identities this machine keeps, held in
//! memory and written through [`Shelf`], and what a change to one does to its
//! sessions.

use crate::{
    Runtime,
    identity::{Shelf, Store as _},
};
use protocol::{
    agent::{Identity, Roster},
    agents::Handler,
    choices::Choices,
    session::Event,
};

const GONE: &str = "The agent is gone.";
const TAKEN: &str = "Another agent has that handle.";
const UNWRITTEN: &str = "The agent could not be written.";

impl Handler for Runtime {
    fn create(&mut self, mut identity: Identity) -> Result<Identity, String> {
        if !identity.handle.is_empty() {
            identity.handle = Identity::handle_for(&identity.handle);
            if Shelf::holds(&identity.handle) {
                return Err(TAKEN.to_owned());
            }
        }
        let identity = Shelf::create(identity).ok_or(UNWRITTEN)?;
        self.identities.push(identity.clone());
        self.announce_agents();
        Ok(identity)
    }

    fn update(&mut self, identity: Identity) -> Result<(), String> {
        let at = self.identity_ix(&identity.id).ok_or(GONE)?;
        let handle = Identity::handle_for(match identity.handle.is_empty() {
            true => &identity.name,
            false => &identity.handle,
        });
        let held = &self.identities[at];
        let mut next = Identity {
            handle: held.handle.clone(),
            former: held.former.clone(),
            ..identity
        };
        let written = match handle == next.handle {
            true => Shelf::save(&next),
            false if Shelf::holds(&handle) => return Err(TAKEN.to_owned()),
            false => Shelf::rename(&mut next, &handle),
        };
        if !written {
            return Err(UNWRITTEN.to_owned());
        }
        self.identities[at] = next;
        self.equip(at);
        self.announce_agents();
        Ok(())
    }

    fn rename(&mut self, identity: String, name: String) -> bool {
        self.identity_ix(&identity)
            .is_some_and(|at| self.change_identity(at, |identity| identity.name = name))
    }

    fn remove(&mut self, identity: String) -> bool {
        let Some(at) = self.identity_ix(&identity) else {
            return false;
        };
        let identity = self.identities.remove(at);
        Shelf::remove(&identity.handle);
        self.announce_agents();
        true
    }

    fn snapshot(&mut self) -> Roster {
        self.roster()
    }
}

impl Runtime {
    /// The identities kept and the programs they can run on.
    pub fn roster(&self) -> Roster {
        Roster {
            identities: self.identities.clone(),
            programs: self.listed.clone(),
        }
    }

    pub(crate) fn identity(&self, id: &str) -> Option<&Identity> {
        self.identities.iter().find(|identity| identity.id == id)
    }

    fn identity_ix(&self, id: &str) -> Option<usize> {
        self.identities
            .iter()
            .position(|identity| identity.id == id)
    }

    /// Make `change` to the choices session `id` takes, where it runs an
    /// identity's program as that identity. `false` where it takes none.
    pub(crate) fn choose(&mut self, id: u64, change: impl FnOnce(&mut Choices)) -> bool {
        let owner = self.session(id).and_then(|state| {
            let at = self.identity_ix(state.identity.as_deref()?)?;
            self.identities[at].runs(&state.entry).then_some(at)
        });
        let Some(at) = owner else {
            return false;
        };
        if !self.change_identity(at, |identity| change(&mut identity.choices)) {
            self.emit(
                id,
                Event::Notice {
                    failed: true,
                    text: "Could not save the agent's choice.".to_owned(),
                },
            );
        }
        true
    }

    /// Change the identity at `at` and write it. `false`, changing nothing,
    /// where it would not write.
    fn change_identity(&mut self, at: usize, change: impl FnOnce(&mut Identity)) -> bool {
        let mut next = self.identities[at].clone();
        change(&mut next);
        if !Shelf::save(&next) {
            return false;
        }
        self.identities[at] = next;
        self.equip(at);
        self.announce_agents();
        true
    }

    /// Put the choices of the identity at `at` on every session held as it on
    /// its program.
    fn equip(&mut self, at: usize) {
        let identity = &self.identities[at];
        let (id, choices) = (identity.id.clone(), identity.choices.clone());
        let worn: Vec<u64> = self
            .sessions
            .iter()
            .filter(|(_, held)| {
                held.state.identity.as_ref() == Some(&id)
                    && identity.runs(&held.state.entry)
                    && held.state.preferences != choices
            })
            .map(|(session, _)| *session)
            .collect();
        for session in worn {
            self.emit(
                session,
                Event::Adopted {
                    identity: id.clone(),
                    preferences: choices.clone(),
                },
            );
        }
    }
}

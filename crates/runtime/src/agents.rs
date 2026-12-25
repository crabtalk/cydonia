//! `protocol::agents`: the agent identities and teams this machine keeps, held
//! in memory and written through [`Shelf`] and [`team::File`], what a change to
//! an identity does to its sessions, and what those are told of its team.

use crate::{
    Runtime,
    identity::{Shelf, Store as _},
    team,
};
use protocol::{
    agent::{Identity, Roster},
    agents::Handler,
    choices::Choices,
    session::Event,
    team::Team,
};

const GONE: &str = "The agent is gone.";
const TAKEN: &str = "Another agent has that handle.";
const UNWRITTEN: &str = "The agent could not be written.";
const TEAM_GONE: &str = "The team is gone.";
const TEAMS_UNWRITTEN: &str = "The team could not be written.";

impl Handler for Runtime {
    fn create(&mut self, mut identity: Identity) -> Result<Identity, String> {
        if !identity.handle.is_empty() {
            identity.handle = Identity::handle_for(&identity.handle);
            if Shelf::holds(&identity.handle) {
                return Err(TAKEN.to_owned());
            }
        }
        let identity = Shelf::create(identity).ok_or(UNWRITTEN)?;
        self.roster.identities.push(identity.clone());
        self.announce_agents();
        Ok(identity)
    }

    fn update(&mut self, identity: Identity) -> Result<(), String> {
        let at = self.identity_ix(&identity.id).ok_or(GONE)?;
        let handle = Identity::handle_for(match identity.handle.is_empty() {
            true => &identity.name,
            false => &identity.handle,
        });
        let held = &self.roster.identities[at];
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
        self.roster.identities[at] = next;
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
        let identity = self.roster.identities.remove(at);
        Shelf::remove(&identity.handle);
        if self.roster.team_of(&identity.id).is_some() {
            let mut teams = self.roster.teams.clone();
            for team in &mut teams {
                team.agents.retain(|id| *id != identity.id);
            }
            let file = team::File { teams };
            file.write();
            self.roster.teams = file.teams;
        }
        self.announce_agents();
        true
    }

    fn create_team(&mut self, mut team: Team) -> Result<Team, String> {
        team.name = match team.name.trim() {
            "" => self.roster.free_team_name(),
            name => name.to_owned(),
        };
        team.description = team.description.trim().to_owned();
        team.agents.clear();
        let made = team.clone();
        match self.change_teams(|teams| teams.push(team)) {
            true => Ok(made),
            false => Err(TEAMS_UNWRITTEN.to_owned()),
        }
    }

    fn update_team(&mut self, team: Team) -> Result<(), String> {
        let at = self.team_ix(&team.id).ok_or(TEAM_GONE)?;
        let written = self.change_teams(|teams| {
            let held = &mut teams[at];
            if !team.name.trim().is_empty() {
                held.name = team.name.trim().to_owned();
            }
            held.description = team.description.trim().to_owned();
            held.icon = team.icon;
        });
        match written {
            true => Ok(()),
            false => Err(TEAMS_UNWRITTEN.to_owned()),
        }
    }

    fn delete_team(&mut self, team: String) -> bool {
        self.team_ix(&team).is_some_and(|at| {
            self.change_teams(|teams| {
                teams.remove(at);
            })
        })
    }

    fn move_team(&mut self, team: String, to: usize) -> bool {
        self.team_ix(&team).is_some_and(|at| {
            self.change_teams(|teams| {
                let team = teams.remove(at);
                teams.insert(to.min(teams.len()), team);
            })
        })
    }

    fn place(&mut self, identity: String, team: Option<String>, to: usize) -> bool {
        if self.roster.identity(&identity).is_none() {
            return false;
        }
        let into = match team {
            Some(team) => match self.team_ix(&team) {
                Some(at) => Some(at),
                None => return false,
            },
            None => None,
        };
        self.change_teams(|teams| {
            for team in teams.iter_mut() {
                team.agents.retain(|id| *id != identity);
            }
            if let Some(at) = into {
                let agents = &mut teams[at].agents;
                agents.insert(to.min(agents.len()), identity);
            }
        })
    }

    fn snapshot(&mut self) -> Roster {
        self.roster.clone()
    }
}

impl Runtime {
    /// The identities kept, the programs they can run on and their teams.
    pub fn roster(&self) -> Roster {
        self.roster.clone()
    }

    fn identity_ix(&self, id: &str) -> Option<usize> {
        self.roster
            .identities
            .iter()
            .position(|identity| identity.id == id)
    }

    fn team_ix(&self, id: &str) -> Option<usize> {
        self.roster.teams.iter().position(|team| team.id == id)
    }

    /// Change the teams and write them. `false`, changing nothing, where they
    /// would not write.
    fn change_teams(&mut self, change: impl FnOnce(&mut Vec<Team>)) -> bool {
        let mut next = self.roster.teams.clone();
        change(&mut next);
        if next == self.roster.teams {
            return true;
        }
        let file = team::File { teams: next };
        if !file.write() {
            return false;
        }
        self.roster.teams = file.teams;
        self.announce_agents();
        true
    }

    /// What a session of the identity with this id is told of its team, where
    /// it is in one.
    pub(crate) fn team_context(&self, identity: &str) -> Option<String> {
        let team = self.roster.team_of(identity)?;
        let teammates: Vec<&str> = self
            .roster
            .team_identities(&team.id)
            .into_iter()
            .filter(|held| held.id != identity)
            .map(|held| held.handle.as_str())
            .collect();
        Some(prompts::team(&team.name, &team.description, &teammates))
    }

    /// Make `change` to the choices session `id` takes, where it runs an
    /// identity's program as that identity. `false` where it takes none.
    pub(crate) fn choose(&mut self, id: u64, change: impl FnOnce(&mut Choices)) -> bool {
        let owner = self.session(id).and_then(|state| {
            let at = self.identity_ix(state.identity.as_deref()?)?;
            self.roster.identities[at].runs(&state.entry).then_some(at)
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
        let mut next = self.roster.identities[at].clone();
        change(&mut next);
        if !Shelf::save(&next) {
            return false;
        }
        self.roster.identities[at] = next;
        self.equip(at);
        self.announce_agents();
        true
    }

    /// Put the choices of the identity at `at` on every session held as it on
    /// its program.
    fn equip(&mut self, at: usize) {
        let identity = &self.roster.identities[at];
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

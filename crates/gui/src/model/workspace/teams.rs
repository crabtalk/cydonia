//! The teams of agent identities this machine keeps, as the workspace shows
//! them. Which are folded, and the order of the identities in none, are the
//! sidebar's.
//!
//! A continuation of [`Workspace`]'s one `impl`, the way [`super::spaces`] is.
//! An identity in no team is listed ahead of the teams.

use super::*;
use protocol::{agent::Identity, agents, team::Team};

impl Workspace {
    /// The teams, in the sidebar's order.
    pub fn teams(&self) -> &[Team] {
        &self.roster(Machine::Local).teams
    }

    pub fn team(&self, id: &str) -> Option<&Team> {
        self.roster(Machine::Local).team(id)
    }

    /// The team the identity `agent` is in.
    pub fn team_of(&self, agent: &str) -> Option<&Team> {
        self.roster(Machine::Local).team_of(agent)
    }

    /// The identities in no team, in [`Self::listed_identities`]'s order.
    pub fn teamless_identities(&self) -> Vec<&Identity> {
        self.listed_identities()
            .into_iter()
            .filter(|identity| self.team_of(&identity.id).is_none())
            .collect()
    }

    /// The identities a team holds, in its order.
    pub fn team_identities(&self, id: &str) -> Vec<&Identity> {
        self.roster(Machine::Local).team_identities(id)
    }

    /// Keep `team` after the last one. Answers its id, or why it could not be
    /// kept.
    pub fn create_team(
        &mut self,
        team: Team,
        cx: &mut Context<Self>,
    ) -> Task<Result<String, String>> {
        self.call(Machine::Local, agents::Request::create_team { team }, cx)
            .answered(self, cx, |_, made, _| match made {
                agents::Response::create_team(made) => made.map(|team| team.id),
                _ => unreachable!("another operation"),
            })
    }

    /// Give the team with `team`'s id its name, description and icon. Answers
    /// why it could not.
    pub fn update_team(&mut self, team: Team, cx: &mut Context<Self>) -> Task<Result<(), String>> {
        self.call(Machine::Local, agents::Request::update_team { team }, cx)
            .answered(self, cx, |_, updated, _| match updated {
                agents::Response::update_team(updated) => updated,
                _ => unreachable!("another operation"),
            })
    }

    /// Delete the team. Its identities join the ones in no team, after them.
    pub fn delete_team(&mut self, id: &str, cx: &mut Context<Self>) {
        let Some(team) = self.team(id) else {
            return;
        };
        let (id, freed) = (team.id.clone(), team.agents.clone());
        let delete = agents::Request::delete_team { team: id.clone() };
        self.call(Machine::Local, delete, cx)
            .answered(self, cx, move |this, deleted, cx| {
                if !matches!(deleted, agents::Response::delete_team(true)) {
                    return;
                }
                this.folded_teams.remove(&id);
                let mut order = this.teamless_order();
                order.retain(|agent| !freed.contains(agent));
                order.extend(freed);
                this.agent_order = order;
                this.save();
                cx.notify();
            })
            .detach();
    }

    /// Move the team to place `to` among the teams.
    pub fn move_team(&mut self, id: &str, to: usize, cx: &mut Context<Self>) {
        let team = id.to_owned();
        self.call(Machine::Local, agents::Request::move_team { team, to }, cx)
            .detach();
    }

    /// Put the identity `agent` at place `to` in the team `team`, or among
    /// the identities in no team for `None`, taking it out of the team it was
    /// in.
    pub fn place_agent(
        &mut self,
        agent: &str,
        team: Option<&str>,
        to: usize,
        cx: &mut Context<Self>,
    ) {
        let (agent, teamless) = (agent.to_owned(), team.is_none());
        let place = agents::Request::place {
            identity: agent.clone(),
            team: team.map(str::to_owned),
            to,
        };
        self.call(Machine::Local, place, cx)
            .answered(self, cx, move |this, placed, cx| {
                if !matches!(placed, agents::Response::place(true)) {
                    return;
                }
                let mut order = this.teamless_order();
                order.retain(|id| *id != agent);
                if teamless {
                    order.insert(to.min(order.len()), agent);
                }
                this.agent_order = order;
                this.save();
                cx.notify();
            })
            .detach();
    }

    /// The ids of [`Self::teamless_identities`].
    fn teamless_order(&self) -> Vec<String> {
        self.teamless_identities()
            .into_iter()
            .map(|identity| identity.id.clone())
            .collect()
    }

    /// Whether a team's identities are hidden in the sidebar.
    pub fn team_folded(&self, id: &str) -> bool {
        self.folded_teams.contains(id)
    }

    /// Hide a team's identities in the sidebar, or show them again.
    pub fn toggle_team(&mut self, id: &str, cx: &mut Context<Self>) {
        if !self.folded_teams.remove(id) {
            self.folded_teams.insert(id.to_owned());
        }
        self.save();
        cx.notify();
    }

    /// Whether the sidebar lists the identity's sessions under it.
    pub fn agent_open(&self, id: &str) -> bool {
        self.open_agents.contains(id)
    }

    /// List the identity's sessions under it in the sidebar, or stop.
    pub fn toggle_agent(&mut self, id: &str, cx: &mut Context<Self>) {
        if !self.open_agents.remove(id) {
            self.open_agents.insert(id.to_owned());
        }
        self.save();
        cx.notify();
    }
}

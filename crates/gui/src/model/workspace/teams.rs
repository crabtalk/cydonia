//! The teams of agent identities: which identities are listed together, and
//! in what order. The teams are the runtime's ([`runtime::team::Teams`]);
//! which are folded is the sidebar's.
//!
//! A continuation of [`Workspace`]'s one `impl`, the way [`super::spaces`] is.
//! A team names identities by id; an identity is in one team at a time, and
//! one in none is listed ahead of the teams.

use super::*;
use protocol::agent::Identity;
use runtime::team::Team;

impl Workspace {
    /// The teams, in the sidebar's order.
    pub fn teams(&self) -> &[Team] {
        &self.teams.teams
    }

    pub fn team(&self, id: &str) -> Option<&Team> {
        self.teams.teams.iter().find(|team| team.id == id)
    }

    /// The team the identity `agent` is in.
    pub fn team_of(&self, agent: &str) -> Option<&Team> {
        self.teams.of(agent)
    }

    /// The identities in no team, in [`Self::listed_identities`]'s order.
    pub fn teamless_identities(&self) -> Vec<&Identity> {
        self.listed_identities()
            .into_iter()
            .filter(|identity| self.team_of(&identity.id).is_none())
            .collect()
    }

    /// The identities a team holds, in its order, less any since removed.
    pub fn team_identities(&self, id: &str) -> Vec<&Identity> {
        self.team(id)
            .map(|team| {
                team.agents
                    .iter()
                    .filter_map(|agent| self.identity(agent))
                    .collect()
            })
            .unwrap_or_default()
    }

    /// The first of `Team 1`, `Team 2`, … no team is called.
    pub fn free_team_name(&self) -> String {
        (1..)
            .map(|n| format!("Team {n}"))
            .find(|name| self.teams().iter().all(|team| team.name != *name))
            .unwrap_or_default()
    }

    /// Keep `team` after the last one, called [`Self::free_team_name`] where
    /// its name is blank. Answers its id.
    pub fn new_team(&mut self, mut team: Team, cx: &mut Context<Self>) -> String {
        if team.name.trim().is_empty() {
            team.name = self.free_team_name();
        }
        let id = team.id.clone();
        self.teams.teams.push(team);
        self.teams.save();
        cx.notify();
        id
    }

    /// Give the team `team` names its name, description and icon. A blank
    /// name leaves its name as it was.
    pub fn update_team(&mut self, team: Team, cx: &mut Context<Self>) {
        let Some(held) = self.teams.teams.iter_mut().find(|held| held.id == team.id) else {
            return;
        };
        if !team.name.trim().is_empty() {
            held.name = team.name.trim().to_owned();
        }
        held.description = team.description.trim().to_owned();
        held.icon = team.icon;
        self.teams.save();
        cx.notify();
    }

    /// Drop the team. Its identities join the ones in no team, after them.
    pub fn delete_team(&mut self, id: &str, cx: &mut Context<Self>) {
        let Some(at) = self.teams.teams.iter().position(|team| team.id == id) else {
            return;
        };
        let team = self.teams.teams.remove(at);
        self.folded_teams.remove(id);
        let mut order: Vec<String> = self
            .teamless_identities()
            .iter()
            .map(|identity| identity.id.clone())
            .collect();
        order.retain(|agent| !team.agents.contains(agent));
        order.extend(team.agents);
        self.agent_order = order;
        self.teams.save();
        self.save();
        cx.notify();
    }

    /// Move the team to place `to` among the teams.
    pub fn move_team(&mut self, id: &str, to: usize, cx: &mut Context<Self>) {
        let Some(from) = self.teams.teams.iter().position(|team| team.id == id) else {
            return;
        };
        let team = self.teams.teams.remove(from);
        self.teams
            .teams
            .insert(to.min(self.teams.teams.len()), team);
        self.teams.save();
        cx.notify();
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
        if self.identity(agent).is_none() {
            return;
        }
        let mut teamless: Vec<String> = self
            .teamless_identities()
            .iter()
            .map(|identity| identity.id.clone())
            .filter(|id| id != agent)
            .collect();
        for held in &mut self.teams.teams {
            held.agents.retain(|id| id != agent);
        }
        match team.and_then(|id| self.teams.teams.iter_mut().find(|held| held.id == id)) {
            Some(held) => {
                let at = to.min(held.agents.len());
                held.agents.insert(at, agent.to_owned());
            }
            None => teamless.insert(to.min(teamless.len()), agent.to_owned()),
        }
        self.agent_order = teamless;
        self.teams.save();
        self.save();
        cx.notify();
    }

    /// Take a removed identity out of its team and every list of the
    /// sidebar's.
    pub(super) fn forget_agent(&mut self, agent: &str) {
        for team in &mut self.teams.teams {
            team.agents.retain(|id| id != agent);
        }
        self.teams.save();
        self.agent_order.retain(|id| id != agent);
        self.open_agents.remove(agent);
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

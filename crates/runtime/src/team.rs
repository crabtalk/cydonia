//! Teams of agent identities: which identities work together, and in what
//! order the sidebar lists them. Kept in `~/.config/cydonia/teams.toml`.
//!
//! An identity is in one team at a time. Each session of an identity in a team
//! is told the team's name, description and the rest of its identities — see
//! [`Teams::context`].

use crate::{
    config,
    identity::{Shelf, Store as _},
};
use protocol::agent::Identity;
use serde::{Deserialize, Serialize};
use std::path::PathBuf;

const FILE: &str = "teams.toml";

/// A team of agent identities.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Team {
    /// A UUIDv7, minted when the team is made.
    pub id: String,
    pub name: String,
    /// What the team is for, as its identities' sessions are told it.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub description: String,
    /// The Lucide name of the glyph its row shows. Nothing, or a name the
    /// icon set no longer has, shows `users`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub icon: Option<String>,
    /// Its identities by id, in the order the sidebar lists them.
    #[serde(default)]
    pub agents: Vec<String>,
}

impl Team {
    /// A team holding nothing, called `name`, with a fresh id.
    pub fn new(name: impl Into<String>) -> Self {
        Self {
            id: uuid::Uuid::now_v7().to_string(),
            name: name.into(),
            description: String::new(),
            icon: None,
            agents: Vec::new(),
        }
    }
}

/// Every team, in the sidebar's order.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Teams {
    #[serde(default)]
    pub teams: Vec<Team>,
}

impl Teams {
    fn path() -> Option<PathBuf> {
        config::dir().ok().map(|dir| dir.join(FILE))
    }

    /// The teams as `teams.toml` holds them; none where it is missing or does
    /// not read.
    pub fn load() -> Self {
        config::read_toml(Self::path())
    }

    /// Write them all back.
    pub fn save(&self) {
        if let Some(path) = Self::path() {
            let _ = config::write_toml(&path, self);
        }
    }

    /// The team the identity `agent` (by id) is in.
    pub fn of(&self, agent: &str) -> Option<&Team> {
        self.teams
            .iter()
            .find(|team| team.agents.iter().any(|at| at == agent))
    }

    /// What a session of the identity with the handle `handle` is told of its
    /// team, where it is in one.
    pub fn context(handle: &str) -> Option<String> {
        let identities = Shelf::all();
        let identity = identities.iter().find(|held| held.handle == handle)?;
        let teams = Self::load();
        let team = teams.of(&identity.id)?;
        let teammates: Vec<&str> = team
            .agents
            .iter()
            .filter(|id| **id != identity.id)
            .filter_map(|id| identities.iter().find(|held| held.id == *id))
            .map(|held: &Identity| held.handle.as_str())
            .collect();
        Some(prompts::team(&team.name, &team.description, &teammates))
    }
}

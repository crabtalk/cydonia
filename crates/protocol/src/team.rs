//! Teams of agent identities: which identities work together, and in what
//! order they are listed.

use serde::{Deserialize, Serialize};

/// A team of agent identities. An identity is in one team at a time.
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
    /// Its identities by id, in the order they are listed.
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

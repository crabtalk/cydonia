//! Where the teams of agent identities are kept:
//! `~/.config/cydonia/teams.toml`.

use crate::config;
use protocol::team::Team;
use serde::{Deserialize, Serialize};
use std::path::PathBuf;

const FILE: &str = "teams.toml";

/// `teams.toml`: every team, in the order they are listed.
#[derive(Default, Serialize, Deserialize)]
pub struct File {
    #[serde(default)]
    pub teams: Vec<Team>,
}

impl File {
    fn path() -> Option<PathBuf> {
        config::dir().ok().map(|dir| dir.join(FILE))
    }

    /// The file as it stands; no teams where it is missing or does not read.
    pub fn read() -> Self {
        config::read_toml(Self::path())
    }

    /// Write it whole. `false` where it could not be.
    pub fn write(&self) -> bool {
        Self::path().is_some_and(|path| config::write_toml(&path, self).is_ok())
    }
}

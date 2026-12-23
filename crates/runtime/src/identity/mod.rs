//! Agent identities: a named agent with a workspace, the program it runs on
//! and that program's choices. Kept in `~/.config/cydonia/agents/`, one
//! directory per identity named by its handle, holding `agent.toml`.
//!
//! Without the `desktop` feature there is no config directory, and identities
//! are held in memory for as long as the process runs.

use crate::{config, identity::launch::Creation};
use artifact::session::number::Number;
use mcp::rail;
use protocol::{
    agent::{Agent, Interactive},
    choices::Choices,
};
use serde::{Deserialize, Serialize};
use std::path::PathBuf;

const FILE: &str = "agent.toml";
/// The handle of an identity whose name leaves nothing to make one from.
const FALLBACK_HANDLE: &str = "agent";

pub mod antigravity;
pub mod launch;

/// Where this build keeps identities.
pub type Shelf = Disk;

/// A named agent.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Identity {
    /// A UUIDv7, minted when the identity is made and never reminted. Session
    /// records and links name the identity by it.
    pub id: String,
    /// The name of its directory, and not written inside it. Lowercase
    /// letters, digits and `-`, unique on this machine.
    #[serde(skip)]
    pub handle: String,
    /// The handles it had before, oldest first. Another identity may hold one
    /// now.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub former: Vec<String>,
    pub name: String,
    /// The project directory its sessions run in.
    pub workspace: PathBuf,
    /// The program it runs on, by its registry id in `settings.toml`'s
    /// `[[agents]]`.
    pub acp: String,
    pub avatar: Avatar,
    #[serde(default)]
    pub creation: Creation,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub terminal: Option<Interactive>,
    #[serde(flatten)]
    pub choices: Choices,
}

/// The seed an identity's blob avatar is drawn from, by bezel's
/// `agent::Face::from(u64)`. Written as 16 hex digits: a TOML integer stops at
/// `i64::MAX`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(into = "String", try_from = "String")]
pub struct Avatar(pub u64);

impl Avatar {
    /// A seed off the random bits of a fresh UUIDv7.
    pub fn random() -> Self {
        Self::from(uuid::Uuid::now_v7())
    }
}

/// The low half of the id, which in a UUIDv7 is its random bits.
impl From<uuid::Uuid> for Avatar {
    fn from(id: uuid::Uuid) -> Self {
        Self(id.as_u64_pair().1)
    }
}

impl From<Avatar> for String {
    fn from(avatar: Avatar) -> Self {
        format!("{:016x}", avatar.0)
    }
}

impl TryFrom<String> for Avatar {
    type Error = std::num::ParseIntError;

    fn try_from(hex: String) -> Result<Self, Self::Error> {
        u64::from_str_radix(&hex, 16).map(Self)
    }
}

impl Identity {
    /// One not yet kept: its id minted and its avatar seeded from it, its
    /// handle empty until [`Store::create`] keeps it.
    pub fn new(name: &str, workspace: PathBuf, acp: &str, choices: Choices) -> Self {
        let id = uuid::Uuid::now_v7();
        Self {
            id: id.to_string(),
            handle: String::new(),
            former: Vec::new(),
            name: name.to_owned(),
            workspace,
            acp: acp.to_owned(),
            avatar: Avatar::from(id),
            choices,
            creation: Creation::default(),
            terminal: None,
        }
    }

    /// The handle `name` makes: lowercased, every run of anything but a
    /// letter or a digit one `-`, none at either end.
    pub fn handle_for(name: &str) -> String {
        let mut handle = String::new();
        for c in name.chars().flat_map(char::to_lowercase) {
            if c.is_ascii_alphanumeric() {
                handle.push(c);
            } else if !handle.is_empty() && !handle.ends_with('-') {
                handle.push('-');
            }
        }
        let handle = handle.trim_end_matches('-');
        match handle.is_empty() {
            true => FALLBACK_HANDLE.to_owned(),
            false => handle.to_owned(),
        }
    }

    /// Whether `number` is one it gave a session under a handle it had before.
    pub fn outgrew(&self, number: &Number) -> bool {
        number
            .agent
            .as_ref()
            .is_some_and(|handle| self.former.contains(handle))
    }

    /// Whether `agent` is the program it runs, named as [`Agent::named`]
    /// finds it: by registry id, else by name. Its choices are that program's
    /// alone.
    pub fn runs(&self, agent: &Agent) -> bool {
        agent.id.as_deref() == Some(self.acp.as_str()) || agent.name == self.acp
    }
}

impl From<&Identity> for protocol::agent::Identity {
    fn from(identity: &Identity) -> Self {
        Self {
            id: identity.id.clone(),
            name: identity.name.clone(),
            workspace: identity.workspace.clone(),
            acp: identity.acp.clone(),
            avatar: identity.avatar.0,
        }
    }
}

/// The identity as the tools offer it for a new session.
impl From<&Identity> for rail::Agent {
    fn from(identity: &Identity) -> Self {
        Self {
            name: identity.name.clone(),
            id: Some(identity.id.clone()),
            workspace: Some(identity.workspace.clone()),
            mode: identity.creation.resolve(None),
        }
    }
}

/// What keeps identities.
pub trait Store {
    /// Every identity held, in no order.
    fn all() -> Vec<Identity>;

    /// Write one back under its handle.
    fn save(identity: &Identity);

    /// Remove the identity under `handle`, its directory with it.
    fn remove(handle: &str);

    /// Give `identity` the handle `to`, and write it back there with the one it
    /// had among its former. `false`, changing nothing, where `to` is taken or
    /// `identity` is not held.
    fn rename(identity: &mut Identity, to: &str) -> bool;

    /// Whether an identity is held under `handle`.
    fn holds(handle: &str) -> bool;

    /// Ready to take a new identity; `false` where nothing can be written.
    fn prepare() -> bool;

    /// Keep `identity`, under its handle, or with none one made from its name,
    /// suffixed clear of those already here.
    fn create(mut identity: Identity) -> Option<Identity> {
        if !Self::prepare() {
            return None;
        }
        let asked = match identity.handle.is_empty() {
            true => &identity.name,
            false => &identity.handle,
        };
        identity.handle = artifact::id::suffixed(&Identity::handle_for(asked), Self::holds);
        Self::save(&identity);
        Some(identity)
    }
}

/// `~/.config/cydonia/agents/`, one directory per identity.
pub struct Disk;

impl Disk {
    fn dir() -> Option<PathBuf> {
        config::dir().ok().map(|dir| dir.join("agents"))
    }

    fn home(handle: &str) -> Option<PathBuf> {
        Some(Self::dir()?.join(handle))
    }

    fn read(handle: &str) -> Option<Identity> {
        let body = std::fs::read_to_string(Self::home(handle)?.join(FILE)).ok()?;
        let mut identity: Identity = toml::from_str(&body).ok()?;
        identity.handle = handle.to_owned();
        Some(identity)
    }
}

impl Store for Disk {
    fn all() -> Vec<Identity> {
        let Some(dir) = Self::dir() else {
            return Vec::new();
        };
        let Ok(entries) = std::fs::read_dir(dir) else {
            return Vec::new();
        };
        entries
            .flatten()
            .filter(|entry| entry.path().is_dir())
            .filter_map(|entry| Self::read(entry.file_name().to_str()?))
            .collect()
    }

    fn save(identity: &Identity) {
        let Some(home) = Self::home(&identity.handle) else {
            return;
        };
        if std::fs::create_dir_all(&home).is_ok() {
            let _ = config::write_toml(&home.join(FILE), identity);
        }
    }

    fn remove(handle: &str) {
        if let Some(home) = Self::home(handle) {
            let _ = std::fs::remove_dir_all(home);
        }
    }

    fn rename(identity: &mut Identity, to: &str) -> bool {
        let (Some(from), Some(home)) = (Self::home(&identity.handle), Self::home(to)) else {
            return false;
        };
        if home.exists() || std::fs::rename(from, home).is_err() {
            return false;
        }
        let left = std::mem::replace(&mut identity.handle, to.to_owned());
        identity
            .former
            .retain(|handle| *handle != left && handle != to);
        identity.former.push(left);
        Self::save(identity);
        true
    }

    fn holds(handle: &str) -> bool {
        Self::home(handle).is_some_and(|home| home.exists())
    }

    fn prepare() -> bool {
        Self::dir().is_some_and(|dir| std::fs::create_dir_all(dir).is_ok())
    }
}

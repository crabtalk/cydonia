//! Where agent identities are kept: a named agent with a workspace, the
//! program it runs on and that program's choices. Kept in
//! `~/.config/cydonia/agents/`, one directory per identity named by its
//! handle, holding `agent.toml`.
//!
//! Without the `desktop` feature there is no config directory, and identities
//! are held in memory for as long as the process runs.

use crate::config;
use protocol::agent::Identity;
use std::path::PathBuf;

const FILE: &str = "agent.toml";

pub mod antigravity;
pub mod launch;

/// Where this build keeps identities.
pub type Shelf = Disk;

/// What keeps identities.
pub trait Store {
    /// Every identity held, in no order.
    fn all() -> Vec<Identity>;

    /// Write one back under its handle. `false` where it could not be.
    fn save(identity: &Identity) -> bool;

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
        Self::save(&identity).then_some(identity)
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

    fn save(identity: &Identity) -> bool {
        let Some(home) = Self::home(&identity.handle) else {
            return false;
        };
        let written = Identity {
            handle: String::new(),
            ..identity.clone()
        };
        std::fs::create_dir_all(&home).is_ok()
            && config::write_toml(&home.join(FILE), &written).is_ok()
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

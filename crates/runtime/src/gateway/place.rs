//! What an app's page saved of its place, by the call it shows: one file
//! each, under the data directory, readable by its owner alone.

use crate::config;
use anyhow::Result;
use artifact::fs;
use sha2::{Digest as _, Sha256};
use std::{
    io::{Error, ErrorKind},
    path::{Path, PathBuf},
};

/// Holds a directory for each session and one for the pages in tabs, with one
/// for each server in it.
const DIR: &str = "app-places";
/// The directory of the calls that are in no session.
const TABS: &str = "tabs";

/// Where one call's page keeps its place.
pub(crate) struct Place(PathBuf);

/// A name for the file system: a session's file, and so a call in it, may be
/// from anywhere.
fn named(parts: &[&str]) -> String {
    let mut digest = Sha256::new();
    for part in parts {
        digest.update(part.len().to_le_bytes());
        digest.update(part);
    }
    format!("{:x}", digest.finalize())[..32].to_owned()
}

/// `Ok` for what was not there.
fn gone(removed: std::io::Result<()>) -> std::io::Result<()> {
    removed.or_else(|why| match why.kind() {
        ErrorKind::NotFound => Ok(()),
        _ => Err(why),
    })
}

fn dir() -> Result<PathBuf> {
    Ok(config::data_dir()?.join(DIR))
}

/// The directory of the session filed as `record` in the project at `cwd`, or
/// of the pages in tabs.
fn holder(session: Option<(&Path, &str)>) -> Result<PathBuf> {
    let name = match session {
        Some((cwd, record)) => named(&[&cwd.to_string_lossy(), record]),
        None => TABS.to_owned(),
    };
    Ok(dir()?.join(name))
}

fn drop_dir(dir: Result<PathBuf>) {
    let dropped = dir.and_then(|dir| Ok(gone(std::fs::remove_dir_all(dir))?));
    if let Err(why) = dropped {
        eprintln!("cydonia: dropping what app pages saved: {why:#}");
    }
}

impl Place {
    /// The place of call `call` of `server`, in `session` or in a tab.
    /// Refused for a call without an id.
    pub(crate) fn of(session: Option<(&Path, &str)>, server: &str, call: &str) -> Result<Self> {
        if call.is_empty() {
            return Err(Error::from(ErrorKind::InvalidInput).into());
        }
        let file = format!("{}.json", named(&[call]));
        Ok(Self(holder(session)?.join(named(&[server])).join(file)))
    }

    pub(crate) fn read(&self) -> Result<Option<String>> {
        match std::fs::read_to_string(&self.0) {
            Ok(state) => Ok(Some(state)),
            Err(why) if why.kind() == ErrorKind::NotFound => Ok(None),
            Err(why) => Err(why.into()),
        }
    }

    /// Keep `state`, or nothing. It is on disk once this answers.
    pub(crate) fn save(&self, state: Option<&str>) -> Result<()> {
        match state {
            Some(state) => fs::save_private(&self.0, state)?,
            None => gone(std::fs::remove_file(&self.0))?,
        }
        Ok(())
    }

    /// Drop what the pages of a session saved.
    pub(crate) fn drop_session(cwd: &Path, record: &str) {
        drop_dir(holder(Some((cwd, record))));
    }

    /// Drop what `server`'s pages in tabs saved.
    pub(super) fn drop_tabs(server: &str) {
        drop_dir(holder(None).map(|dir| dir.join(named(&[server]))));
    }

    /// Drop what all of `server`'s pages saved.
    pub(super) fn drop_server(server: &str) {
        let Ok(held) = dir().and_then(|dir| Ok(std::fs::read_dir(dir)?)) else {
            return;
        };
        for holder in held.flatten() {
            drop_dir(Ok(holder.path().join(named(&[server]))));
        }
    }
}

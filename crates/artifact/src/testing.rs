//! Fixtures for tests of this crate and of the crates built on it.

use crate::{
    entry,
    kind::Kind,
    project::{self, Project as _},
    session::record::Record,
};
use serde_json::json;
use std::{
    fs,
    path::{Path, PathBuf},
};
use tempfile::TempDir;

/// A directory of its own under the system's temporary directory, removed
/// with everything in it when dropped. Its name starts `cydonia-<name>-`.
pub struct Scratch(TempDir);

impl Scratch {
    pub fn new(name: &str) -> Self {
        let dir = tempfile::Builder::new()
            .prefix(&format!("cydonia-{name}-"))
            .tempdir()
            .expect("a temporary directory");
        Self(dir)
    }

    /// [`Self::new`], with `XDG_CONFIG_HOME` set to its `config/`: the app's
    /// configuration is kept in it. Sound only before the test starts a
    /// thread, in a process of its own, as nextest runs each test.
    pub fn config_home(name: &str) -> Self {
        let scratch = Self::new(name);
        let config = scratch.path().join("config");
        fs::create_dir_all(&config).expect("the config directory");
        // SAFETY: see above.
        unsafe { std::env::set_var("XDG_CONFIG_HOME", config) };
        scratch
    }

    pub fn path(&self) -> &Path {
        self.0.path()
    }

    /// The directory `name` under it, made now: a project of its own beside
    /// any others the test makes.
    pub fn project(&self, name: &str) -> PathBuf {
        let path = self.path().join(name);
        fs::create_dir_all(&path).expect("the project's directory");
        path
    }

    /// The store over the directory itself as a project.
    pub fn store(&self) -> project::fs::Project {
        project::fs::Project::new(self.path())
    }

    /// File a session in its store that said `said`, each pair a user's
    /// message and the agent's answer, and answer its reference, `#<number>`.
    pub fn file_session(&self, said: &[(&str, &str)]) -> String {
        let store = self.store();
        let id = store.create_session().expect("a session");
        let items: Vec<_> = said
            .iter()
            .flat_map(|(asked, answered)| [json!({ "User": asked }), json!({ "Agent": answered })])
            .collect();
        let record: Record = serde_json::from_value(json!({
            "id": id, "agent": "claude", "title": "Talk", "name": null,
            "updated": 0, "items": items,
        }))
        .expect("a record");
        store.save_session(&record).expect("the session saved");
        let number = entry::number(self.path(), Kind::Session, &id).expect("a number");
        format!("#{number}")
    }
}

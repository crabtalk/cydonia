//! Fixtures for tests of the runtime and of the window built on it.

use crate::git;
use artifact::testing::Scratch;
use protocol::{
    agent::Agent,
    file::{Change, Diff},
};
use std::{path::Path, process::Command};

/// An agent run as `command` with `args`, under no registry id.
pub fn agent(command: &str, args: &[&str]) -> Agent {
    Agent {
        name: "test".into(),
        id: None,
        command: command.into(),
        args: args.iter().map(|arg| (*arg).to_owned()).collect(),
        env: Default::default(),
    }
}

/// A git repository in a [`Scratch`], on `main`, with an identity of its
/// own and none of the machine's configuration.
pub struct Repo(Scratch);

impl Repo {
    pub fn new() -> Self {
        let repo = Self(Scratch::new("git"));
        repo.git(&["init", "-b", "main"]);
        repo.git(&["config", "user.name", "Git tests"]);
        repo.git(&["config", "user.email", "git-tests@example.invalid"]);
        repo.git(&["config", "commit.gpgsign", "false"]);
        repo.git(&["config", "core.autocrlf", "false"]);
        repo
    }

    pub fn path(&self) -> &Path {
        self.0.path()
    }

    /// Run git in it with `args`, which must succeed.
    pub fn git(&self, args: &[&str]) {
        let output = Command::new("git")
            .arg("-C")
            .arg(self.path())
            .args(args)
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .output()
            .expect("git runs");
        assert!(
            output.status.success(),
            "{args:?}: {}",
            String::from_utf8_lossy(&output.stderr)
        );
    }

    pub fn write(&self, path: &str, text: impl AsRef<[u8]>) {
        std::fs::write(self.path().join(path), text).expect("the file written");
    }

    /// Stage everything and commit it.
    pub fn commit(&self) {
        self.git(&["add", "--all"]);
        self.git(&["commit", "-m", "test: fixture"]);
    }

    /// The changes [`git::status`] reads.
    pub fn files(&self) -> Vec<Change> {
        git::status(self.path())
            .expect("a status")
            .expect("a repository")
            .files
    }

    /// `file`'s [`git::diff`], with its sources when `sources` says so.
    pub fn diff(&self, file: &Change, sources: bool) -> Diff {
        git::diff(self.path(), file, sources).expect("a diff")
    }
}

impl Default for Repo {
    fn default() -> Self {
        Self::new()
    }
}

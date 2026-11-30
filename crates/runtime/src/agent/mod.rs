//! The agents this machine runs: a program entry, how a session reaches it
//! ([`acp`]), the MCP servers it is offered ([`mcp`]) and the one this app
//! answers as ([`serve`]).

use cydonia_acp::agents::{self, program::Program};
use serde::{Deserialize, Serialize};
use skills::Harness;
use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
};

/// The launchers that resolve a package name on every run.
const RUNNERS: [&str; 3] = ["npx", "bunx", "pnpx"];

pub mod acp;
pub mod context;
pub mod mcp;
pub mod path;
pub mod serve;

/// One launchable ACP agent: `command args...` spawned over stdio.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Agent {
    pub name: String,
    /// The registry agent this was installed from, when it came from there.
    /// A hand-written entry has none, and is never touched by the installer.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub id: Option<String>,
    pub command: String,
    #[serde(default)]
    pub args: Vec<String>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub env: BTreeMap<String, String>,
}

impl Agent {
    /// An entry for each program whose own CLI speaks ACP and is where
    /// `lookup` says, among those no entry in `held` already names: the
    /// command found, under the program's first registry id. Found on every
    /// load and never written to `settings.toml`.
    pub fn found(held: &[Agent], lookup: impl Fn(Program) -> Option<PathBuf>) -> Vec<Agent> {
        Program::ALL
            .into_iter()
            .filter(|program| !held.iter().any(|agent| agent.program() == Some(*program)))
            .filter_map(|program| {
                let (_, args) = program.native()?;
                let command = lookup(program)?;
                Some(Agent {
                    name: program.title().to_owned(),
                    id: program.registry_ids().first().map(|id| (*id).to_owned()),
                    command: command.to_string_lossy().into_owned(),
                    args: args.iter().map(|arg| (*arg).to_owned()).collect(),
                    env: BTreeMap::new(),
                })
            })
            .collect()
    }

    pub fn program(&self) -> Option<Program> {
        Program::ALL
            .into_iter()
            .find(|program| match self.id.as_deref() {
                Some(id) => program.registry_ids().contains(&id),
                None => {
                    program.recognizes_command(Path::new(&self.command))
                        || self
                            .args
                            .iter()
                            .any(|arg| Some(agents::package_name(arg)) == program.package())
                }
            })
    }

    pub fn harness(&self) -> Option<Harness> {
        self.program()
            .and_then(|program| Harness::try_from(program).ok())
    }

    /// What an agent identity names it by: its registry id, or its name for a
    /// hand-written entry.
    pub fn reference(&self) -> &str {
        self.id.as_deref().unwrap_or(&self.name)
    }

    /// Whether every npm package this entry names carries an exact version.
    /// `npx pkg@latest` resolves against the registry on every launch, which is
    /// a different program each time.
    pub fn pinned(&self) -> bool {
        if !RUNNERS.contains(&self.command.as_str()) {
            return true;
        }
        self.args
            .iter()
            .filter(|arg| !arg.starts_with('-'))
            .all(|spec| {
                let name = agents::package_name(spec);
                spec.len() > name.len()
                    && spec[name.len() + 1..].starts_with(|c: char| c.is_ascii_digit())
            })
    }
}

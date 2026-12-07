//! An agent program on a machine: `command args...`, spawned over stdio.

use cydonia_acp_agents::{self as agents, program::Program};
use serde::{Deserialize, Serialize};
use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
};

/// The launchers that resolve a package name on every run.
const RUNNERS: [&str; 3] = ["npx", "bunx", "pnpx"];

/// An agent identity a machine keeps, as its controllers are told of it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Identity {
    pub id: String,
    pub name: String,
    /// The project directory its sessions run in, on its machine.
    pub workspace: PathBuf,
    /// The program it runs on, by its registry id in its machine's
    /// `settings.toml`.
    pub acp: String,
    /// The seed its avatar is drawn from.
    pub avatar: u64,
}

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

    /// The agent in `agents` that `id` names, its registry id, falling back
    /// to the first named `name`.
    pub fn named<'a>(agents: &'a [Self], id: Option<&str>, name: &str) -> Option<&'a Self> {
        id.and_then(|id| agents.iter().find(|agent| agent.id.as_deref() == Some(id)))
            .or_else(|| agents.iter().find(|agent| agent.name == name))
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

/// How an agent runs in a terminal: `command args...`, with `env` set.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Interactive {
    #[serde(default)]
    pub command: String,
    #[serde(default)]
    pub args: Vec<String>,
    #[serde(default)]
    pub env: BTreeMap<String, String>,
}

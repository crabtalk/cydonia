//! The agents of a machine: the identities it keeps, and the programs they
//! run on, `command args...` spawned over stdio.

use crate::{choices::Choices, team::Team};
use artifact::session::{mode::Mode, number::Number};
use cydonia_acp_agents::{self as agents, program::Program};
use serde::{Deserialize, Serialize};
use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
};

/// The launchers that resolve a package name on every run.
const RUNNERS: [&str; 3] = ["npx", "bunx", "pnpx"];
/// The handle of an identity whose name leaves nothing to make one from.
const FALLBACK_HANDLE: &str = "agent";

/// A named agent: an agent identity its machine keeps.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Identity {
    /// A UUIDv7, minted when the identity is made and never reminted. Session
    /// records and links name the identity by it.
    pub id: String,
    /// The name of its directory. Lowercase letters, digits and `-`, unique
    /// on its machine. Empty where it is not yet kept, and in its file.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub handle: String,
    /// The handles it had before, oldest first. Another identity may hold one
    /// now.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub former: Vec<String>,
    pub name: String,
    /// The project directory its sessions run in, on its machine.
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
    /// handle empty until its machine keeps it.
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

/// What a new session of an identity opens in.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Creation {
    #[default]
    Gui,
    Terminal,
    Choose,
}

impl Creation {
    pub const ALL: [Self; 3] = [Self::Gui, Self::Terminal, Self::Choose];

    pub fn resolve(self, explicit: Option<Mode>) -> Mode {
        explicit.unwrap_or(match self {
            Self::Gui | Self::Choose => Mode::Gui,
            Self::Terminal => Mode::Terminal,
        })
    }
}

impl std::fmt::Display for Creation {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::Gui => "GUI",
            Self::Terminal => "Terminal",
            Self::Choose => "Choose on creation",
        })
    }
}

/// The agent identities a machine keeps and the programs they can run on, in
/// no order, and the teams the identities are in: what the `agents` service
/// holds, pushed whole when any of it changes.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Roster {
    pub identities: Vec<Identity>,
    /// What its `settings.toml` lists, and what its `PATH` holds besides.
    pub programs: Vec<Agent>,
    /// In the order they are listed. One may name an identity since removed.
    pub teams: Vec<Team>,
}

impl Roster {
    /// The identity with this id.
    pub fn identity(&self, id: &str) -> Option<&Identity> {
        self.identities.iter().find(|identity| identity.id == id)
    }

    /// The identity `handle` names among those `among` holds for: the one with
    /// that handle, else one that had it before.
    pub fn named(&self, handle: &str, among: impl Fn(&Identity) -> bool) -> Option<&Identity> {
        let among = || self.identities.iter().filter(|identity| among(identity));
        among()
            .find(|identity| identity.handle == handle)
            .or_else(|| among().find(|identity| identity.former.iter().any(|had| had == handle)))
    }

    /// The program an identity names as `acp` — see [`Agent::reference`].
    pub fn program(&self, acp: &str) -> Option<&Agent> {
        Agent::named(&self.programs, Some(acp), acp)
    }

    /// The team with this id.
    pub fn team(&self, id: &str) -> Option<&Team> {
        self.teams.iter().find(|team| team.id == id)
    }

    /// The team the identity with this id is in.
    pub fn team_of(&self, identity: &str) -> Option<&Team> {
        self.teams
            .iter()
            .find(|team| team.agents.iter().any(|id| id == identity))
    }

    /// The identities the team with this id holds, in its order.
    pub fn team_identities(&self, id: &str) -> Vec<&Identity> {
        self.team(id)
            .into_iter()
            .flat_map(|team| &team.agents)
            .filter_map(|identity| self.identity(identity))
            .collect()
    }

    /// The first of `Team 1`, `Team 2`, … no team is called.
    pub fn free_team_name(&self) -> String {
        (1..)
            .map(|n| format!("Team {n}"))
            .find(|name| self.teams.iter().all(|team| team.name != *name))
            .unwrap_or_default()
    }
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

//! Personal session choices, scoped to a project and agent, outside the repository.

use crate::config;
use anyhow::Result;
use cydonia_acp::proto::SessionConfigOptionValue;
use protocol::{
    agent::Agent,
    choices::{Choices, Offers},
};
use serde::{Deserialize, Serialize};
use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
};

/// Every agent's [`Offers`] per project, read from `session-preferences.json`
/// once and written through. Every composer and default reads offers here.
#[derive(Default)]
pub struct OfferCache(BTreeMap<String, BTreeMap<PathBuf, Offers>>);

impl OfferCache {
    /// Read the cache in, once, at launch.
    pub fn load() -> Self {
        let mut cache = Self::default();
        for (cwd, agents) in path().and_then(|path| read(&path)).unwrap_or_default() {
            for (key, agent) in agents {
                if !agent.offers.is_empty() {
                    cache
                        .0
                        .entry(key)
                        .or_default()
                        .insert(cwd.clone(), agent.offers);
                }
            }
        }
        cache
    }

    /// What `agent` offers in the project at `cwd`: its offers there, else
    /// its offers in another project, else nothing.
    pub fn get(&self, cwd: &Path, agent: &Agent) -> Offers {
        let Some(projects) = self.0.get(&agent_key(agent)) else {
            return Offers::default();
        };
        projects
            .get(cwd)
            .or_else(|| projects.values().next())
            .cloned()
            .unwrap_or_default()
    }

    /// Keep what `agent` offered on connecting in the project at `cwd`.
    pub fn remember(&mut self, cwd: &Path, agent: &Agent, offers: Offers) -> Result<()> {
        edit(cwd, agent, |agent| agent.offers = offers.clone())?;
        self.0
            .entry(agent_key(agent))
            .or_default()
            .insert(cwd.to_path_buf(), offers);
        Ok(())
    }
}

#[derive(Default, Serialize, Deserialize)]
#[serde(default)]
struct AgentChoices {
    defaults: Choices,
    sessions: BTreeMap<String, Choices>,
    offers: Offers,
}

type Stored = BTreeMap<PathBuf, BTreeMap<String, AgentChoices>>;

fn path() -> Result<PathBuf> {
    Ok(config::dir()?.join("session-preferences.json"))
}

pub fn agent_key(agent: &Agent) -> String {
    agent
        .id
        .as_ref()
        .map_or_else(|| format!("name:{}", agent.name), |id| format!("id:{id}"))
}

fn read(path: &Path) -> Result<Stored> {
    match std::fs::read(path) {
        Ok(bytes) => Ok(serde_json::from_slice(&bytes)?),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(Stored::default()),
        Err(error) => Err(error.into()),
    }
}

/// Every agent's choices in one project, as the file held them when read.
/// Reading them parses the choices of every project.
pub(crate) struct Kept(BTreeMap<String, AgentChoices>);

impl Kept {
    pub(crate) fn read(cwd: &Path) -> Self {
        let mut stored = path().and_then(|path| read(&path)).unwrap_or_default();
        Self(stored.remove(cwd).unwrap_or_default())
    }

    /// The choices of `session` on `agent`, or the agent's defaults here.
    pub(crate) fn choices(&self, agent: &Agent, session: Option<&str>) -> Choices {
        let Some(agent) = self.0.get(&agent_key(agent)) else {
            return Choices::default();
        };
        session
            .and_then(|session| agent.sessions.get(session))
            .unwrap_or(&agent.defaults)
            .clone()
    }
}

pub fn load(cwd: &Path, agent: &Agent, session: Option<&str>) -> Choices {
    Kept::read(cwd).choices(agent, session)
}

fn edit(cwd: &Path, agent: &Agent, change: impl FnOnce(&mut AgentChoices)) -> Result<()> {
    rewrite(|stored| {
        change(
            stored
                .entry(cwd.to_path_buf())
                .or_default()
                .entry(agent_key(agent))
                .or_default(),
        )
    })
}

fn rewrite(change: impl FnOnce(&mut Stored)) -> Result<()> {
    let path = path()?;
    let mut stored = read(&path)?;
    let before = serde_json::to_vec(&stored)?;
    change(&mut stored);
    let after = serde_json::to_vec(&stored)?;
    if before == after {
        return Ok(());
    }
    artifact::fs::save(&path, after)?;
    Ok(())
}

/// Drop the choices of session `id` in the project at `cwd`, under every agent.
pub fn forget_session(cwd: &Path, id: &str) -> Result<()> {
    keep_sessions_where(cwd, |session| session != id)
}

/// Drop the choices of every session in the project at `cwd` that `ids` does
/// not name. Each agent's defaults stay.
pub fn keep_sessions<'a>(cwd: &Path, ids: impl IntoIterator<Item = &'a str>) -> Result<()> {
    let ids: std::collections::BTreeSet<&str> = ids.into_iter().collect();
    keep_sessions_where(cwd, |session| ids.contains(session))
}

fn keep_sessions_where(cwd: &Path, keep: impl Fn(&str) -> bool) -> Result<()> {
    rewrite(|stored| {
        if let Some(project) = stored.get_mut(cwd) {
            for agent in project.values_mut() {
                agent.sessions.retain(|session, _| keep(session));
            }
        }
    })
}

pub fn remember_mode(cwd: &Path, agent: &Agent, mode: &str) -> Result<()> {
    edit(cwd, agent, |agent| agent.defaults.mode = Some(mode.into()))
}

pub fn remember_config(
    cwd: &Path,
    agent: &Agent,
    id: &str,
    value: SessionConfigOptionValue,
) -> Result<()> {
    edit(cwd, agent, |agent| {
        agent.defaults.config.insert(id.into(), value);
    })
}

pub fn remember_session(cwd: &Path, agent: &Agent, id: &str, choices: &Choices) -> Result<()> {
    edit(cwd, agent, |agent| {
        agent.sessions.insert(id.into(), choices.clone());
    })
}

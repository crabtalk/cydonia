//! The MCP servers offered to every agent, and the registry they come from.
//!
//! `mcp.toml` is machine-written, like the app's `state.toml`: the settings
//! window owns it and rewrites it whole. Everything the file can hold is a
//! field on [`McpServer`], so a hand-added `env` survives that round trip —
//! comments do not.
//!
//! Searching is not cached because [`registry::search`] is not cacheable: the
//! catalog runs to thousands of entries and the query is answered server-side.

use crate::config;
use anyhow::{Context, Result, bail};
use cydonia_acp::agents::mcp::{self as registry, Distribution};
use serde::{Deserialize, Serialize};
use std::{collections::BTreeMap, path::PathBuf};
use url::Url;

const BYPASS_ENV: [&str; 2] = ["NO_PROXY", "no_proxy"];
const LOOPBACK: &str = "localhost,127.0.0.1,::1";

/// One MCP server offered to agents: either a local `command args...` over
/// stdio, or a remote `url`, which needs the agent to advertise HTTP MCP.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct McpServer {
    pub name: String,
    #[serde(default = "enabled_by_default")]
    pub enabled: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub command: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub args: Vec<String>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub env: BTreeMap<String, String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub url: Option<String>,
    /// The registry id this came from, when it came from there.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub id: Option<String>,
}

const fn enabled_by_default() -> bool {
    true
}

impl McpServer {
    /// An enabled server from what a person types: `address` is an `http(s)`
    /// URL, or a command line as a shell reads it, `KEY=value` words before the
    /// program setting its environment.
    pub fn parse(name: &str, address: &str) -> Result<Self> {
        let (name, address) = (name.trim(), address.trim());
        // Agents build tool names out of it, which allow no other characters.
        let plain = |ch: char| ch.is_ascii_alphanumeric() || matches!(ch, '-' | '_');
        if name.is_empty() || !name.chars().all(plain) {
            bail!("A name takes letters, digits, - and _.");
        }
        if name.eq_ignore_ascii_case(mcp::Server::NAME) {
            bail!("{name} is the name of Cydonia's own server.");
        }
        let mut server = Self {
            name: name.to_owned(),
            enabled: true,
            command: None,
            args: Vec::new(),
            env: BTreeMap::new(),
            url: None,
            id: None,
        };
        if address.starts_with("http://") || address.starts_with("https://") {
            Url::parse(address).context("That address does not read as a URL.")?;
            server.url = Some(address.to_owned());
            return Ok(server);
        }
        let mut words = shell_words::split(address)
            .context("That command does not read: a quote is left open.")?
            .into_iter()
            .peekable();
        while let Some((key, value)) = words.peek().and_then(|word| assignment(word)) {
            server.env.insert(key, value);
            words.next();
        }
        server.command = Some(words.next().context("Give a command or a URL.")?);
        server.args = words.collect();
        Ok(server)
    }

    /// The address or the command line, as [`Self::parse`] reads it back.
    pub fn address(&self) -> String {
        match (&self.command, &self.url) {
            (Some(command), _) => self
                .env
                .iter()
                .map(|(key, value)| format!("{key}={}", shell_words::quote(value)))
                .chain(
                    [command]
                        .into_iter()
                        .chain(&self.args)
                        .map(|word| shell_words::quote(word).into_owned()),
                )
                .collect::<Vec<_>>()
                .join(" "),
            (None, Some(url)) => url.clone(),
            (None, None) => String::new(),
        }
    }
}

/// `KEY=value`, where `word` is one.
fn assignment(word: &str) -> Option<(String, String)> {
    let (key, value) = word.split_once('=')?;
    let named = !key.is_empty()
        && !key.starts_with(|ch: char| ch.is_ascii_digit())
        && key
            .chars()
            .all(|ch| ch.is_ascii_alphanumeric() || ch == '_');
    named.then(|| (key.to_owned(), value.to_owned()))
}

#[derive(Debug, Default, Serialize, Deserialize)]
struct Store {
    #[serde(default)]
    servers: Vec<McpServer>,
}

fn path() -> Option<PathBuf> {
    config::dir().ok().map(|dir| dir.join("mcp.toml"))
}

/// Every MCP server the user has added, enabled or not.
pub fn servers() -> Vec<McpServer> {
    config::read_toml::<Store>(path()).servers
}

fn save(servers: Vec<McpServer>) -> Result<()> {
    let path = path().context("no config directory on this system")?;
    config::write_toml(&path, &Store { servers })
        .with_context(|| format!("writing {}", path.display()))
}

/// Add `server`, or replace the one already under its name — the name is what
/// the agent sees, so two of them would be one server as far as it can tell.
pub fn put(server: McpServer) -> Result<()> {
    let mut servers = servers();
    match servers.iter_mut().find(|held| held.name == server.name) {
        Some(held) => *held = server,
        None => servers.push(server),
    }
    save(servers)
}

pub fn remove(name: &str) -> Result<()> {
    let mut servers = servers();
    servers.retain(|server| server.name != name);
    save(servers)
}

/// Put the server where an agent can reach it and name it in `mcp.toml`.
/// Blocking: an npm-distributed server is installed here.
pub fn install(server: &registry::Server) -> Result<()> {
    let command = server.install(&config::data_dir()?, |_| {})?;
    let url = match &server.distribution {
        Distribution::Remote { url } => Some(url.clone()),
        _ => None,
    };
    put(McpServer {
        name: server.name.clone(),
        enabled: true,
        command,
        args: Vec::new(),
        env: BTreeMap::new(),
        url,
        id: Some(server.id.clone()),
    })
}

pub fn bypass_environment(env: &BTreeMap<String, String>) -> [(&'static str, String); 2] {
    let bypass = loopback_bypass(
        BYPASS_ENV.map(|key| env.get(key).cloned().or_else(|| std::env::var(key).ok())),
    );
    BYPASS_ENV.map(|key| (key, bypass.clone()))
}

pub fn loopback_bypass(existing: [Option<String>; 2]) -> String {
    let mut entries = Vec::new();
    for value in existing
        .iter()
        .flatten()
        .map(String::as_str)
        .chain([LOOPBACK])
    {
        for entry in value
            .split(',')
            .map(str::trim)
            .filter(|entry| !entry.is_empty())
        {
            if !entries.contains(&entry) {
                entries.push(entry);
            }
        }
    }
    entries.join(",")
}

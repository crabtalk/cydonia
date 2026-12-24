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
use axum::http::{HeaderName, HeaderValue, header};
use cydonia_acp::agents::mcp::{self as registry, Distribution};
use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeMap, HashMap},
    path::PathBuf,
};
use url::{Host, Url};

const BYPASS_ENV: [&str; 2] = ["NO_PROXY", "no_proxy"];
const LOOPBACK: &str = "localhost,127.0.0.1,::1";
/// The headers MCP over HTTP sets itself.
const KEPT_HEADERS: [&str; 8] = [
    "accept",
    "content-length",
    "content-type",
    "host",
    "last-event-id",
    "mcp-method",
    "mcp-protocol-version",
    "mcp-session-id",
];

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
    /// The client Cydonia signs in as, where the user made one at the server.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub client_id: Option<String>,
    /// What every request to `url` carries. Secret, so [`servers`] answers none
    /// and [`put`] writes none: the gateway keeps them.
    #[serde(skip)]
    pub headers: BTreeMap<String, String>,
    /// The registry id this came from, when it came from there.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub id: Option<String>,
}

const fn enabled_by_default() -> bool {
    true
}

impl McpServer {
    /// An enabled server from what a person types: a name and an `http(s)`
    /// URL.
    pub fn parse(name: &str, url: &str) -> Result<Self> {
        let (name, url) = (name.trim(), url.trim());
        // Agents build tool names out of it, which allow no other characters.
        let plain = |ch: char| ch.is_ascii_alphanumeric() || matches!(ch, '-' | '_');
        if name.is_empty() || !name.chars().all(plain) {
            bail!("A name takes letters, digits, - and _.");
        }
        if name.eq_ignore_ascii_case(mcp::Server::NAME) {
            bail!("{name} is the name of Cydonia's own server.");
        }
        let read = Url::parse(url)
            .ok()
            .filter(|url| matches!(url.scheme(), "http" | "https") && url.has_host());
        if read.is_none() {
            bail!("Give the server's URL, starting with https:// or http://.");
        }
        Ok(Self {
            name: name.to_owned(),
            enabled: true,
            command: None,
            args: Vec::new(),
            env: BTreeMap::new(),
            url: Some(url.to_owned()),
            client_id: None,
            headers: BTreeMap::new(),
            id: None,
        })
    }

    /// The headers its requests carry. An error where one cannot be sent, or
    /// would be readable on the way.
    pub fn carried(&self) -> Result<HashMap<HeaderName, HeaderValue>> {
        if !self.headers.is_empty() && !self.is_private() {
            bail!("Headers are sent over https:// only, or to this computer.");
        }
        self.headers
            .iter()
            .map(|(name, value)| {
                let named = HeaderName::try_from(name)
                    .ok()
                    .filter(|named| !KEPT_HEADERS.contains(&named.as_str()))
                    .with_context(|| format!("{name:?} is not a header a server can be sent."))?;
                let mut value = HeaderValue::try_from(value)
                    .with_context(|| format!("The value of {name} cannot be sent in a header."))?;
                value.set_sensitive(true);
                Ok((named, value))
            })
            .collect()
    }

    /// Whether what is sent to it cannot be read on the way: over TLS, or on
    /// this computer.
    pub fn is_private(&self) -> bool {
        self.url
            .as_deref()
            .and_then(|url| Url::parse(url).ok())
            .is_some_and(|url| {
                url.scheme() == "https"
                    || match url.host() {
                        Some(Host::Domain(name)) => name.eq_ignore_ascii_case("localhost"),
                        Some(Host::Ipv4(ip)) => ip.is_loopback(),
                        Some(Host::Ipv6(ip)) => ip.is_loopback(),
                        None => false,
                    }
            })
    }

    /// Whether its headers sign Cydonia in, so no sign-in is used beside them.
    pub fn is_keyed(&self) -> bool {
        self.headers
            .keys()
            .any(|name| name.eq_ignore_ascii_case(header::AUTHORIZATION.as_str()))
    }

    /// Where its URL is, with the port where it names one.
    pub fn host(&self) -> String {
        self.url
            .as_deref()
            .and_then(|url| Url::parse(url).ok())
            .map(|url| url.authority().rsplit('@').next().unwrap_or("").to_owned())
            .unwrap_or_default()
    }

    /// The URL, or the command line as a shell reads it, `KEY=value` words
    /// before the program for its environment.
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
        client_id: None,
        headers: BTreeMap::new(),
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

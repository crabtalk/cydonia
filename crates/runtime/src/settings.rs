//! This machine's `settings.toml`, in its config directory: the parts the
//! runtime reads, and the edits every writer of the file makes through.

use crate::{config, watch};
use anyhow::{Context as _, Result};
use artifact::board::View;
use cydonia_acp::agents::program::Program;
use protocol::agent::Agent;
use serde::Deserialize;
use std::path::PathBuf;

/// What the file is called inside [`config::dir`].
const FILE: &str = "settings.toml";

/// How a new board is laid out where the file does not say.
pub const BOARD_VIEW: View = View::List;

/// `settings.toml` in [`config::dir`].
pub fn path() -> Result<PathBuf> {
    Ok(config::dir()?.join(FILE))
}

/// Hand the file's document to `change`, and write it back when `change`
/// says there is something to keep. Comments in the file survive.
pub fn edit(change: impl FnOnce(&mut toml_edit::DocumentMut) -> Result<bool>) -> Result<()> {
    let path = path()?;
    let body = std::fs::read_to_string(&path).unwrap_or_default();
    let mut doc: toml_edit::DocumentMut =
        body.parse().context("settings.toml is not valid toml")?;
    if !change(&mut doc)? {
        return Ok(());
    }
    std::fs::write(&path, doc.to_string())?;
    Ok(())
}

/// One named table of the document, made explicit if it is not there.
pub fn table<'a>(
    doc: &'a mut toml_edit::DocumentMut,
    name: &str,
) -> Result<&'a mut toml_edit::Table> {
    let item = doc[name].or_insert(toml_edit::table());
    let Some(held) = item.as_table_mut() else {
        anyhow::bail!("`{name}` in settings.toml is not a table");
    };
    held.set_implicit(false);
    Ok(held)
}

/// The agents `listed` in the file, launchable: an entry whose npm package
/// floats is dropped, and an entry is added for each program whose own CLI on
/// the `PATH` speaks ACP and no entry names — see [`Agent::found`].
pub fn agents(mut listed: Vec<Agent>) -> Vec<Agent> {
    listed.retain(Agent::pinned);
    let found = Agent::found(&listed, Program::on_path);
    listed.extend(found);
    listed
}

/// MCP's settings: `[mcp]`, and the browser switches of `[browser]`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Mcp {
    /// Whether the tools are served at all. Nothing is while `[features]
    /// sessions` is off.
    pub serve: bool,
    /// Whether the tools that change a project are offered.
    pub write: bool,
    /// Whether the tools that take an entry off the disk are offered. Read
    /// after [`Self::write`].
    pub delete: bool,
    /// Whether the browser tools that read pages are offered. None are while
    /// `[features.panel] browser` is off.
    pub browser_read: bool,
    /// Whether the browser tools that click and type are offered. Needs
    /// [`Self::browser_read`].
    pub browser_act: bool,
}

/// What `[features]` lets the MCP tools do.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Gates {
    /// Whether the tools are served, and sessions opened.
    pub(crate) sessions: bool,
    /// Whether the browser tools are offered.
    pub(crate) browser: bool,
    /// Whether the film tools are offered.
    pub(crate) films: bool,
}

/// The parts of the file the runtime reads.
#[derive(Default, Deserialize)]
#[serde(default)]
pub(crate) struct File {
    mcp: McpTable,
    browser: BrowserTable,
    features: Features,
    appearance: Appearance,
    watch_bounce: Option<u64>,
}

/// The file's `[[agents]]`, read apart so an entry that does not read leaves
/// the rest of the file to be read.
#[derive(Default, Deserialize)]
#[serde(default)]
pub(crate) struct Listed {
    pub(crate) agents: Vec<Agent>,
}

#[derive(Deserialize)]
#[serde(default)]
struct McpTable {
    serve: bool,
    write: bool,
    delete: bool,
}

#[derive(Deserialize)]
#[serde(default)]
struct BrowserTable {
    agents_read: bool,
    agents_act: bool,
}

#[derive(Deserialize)]
#[serde(default)]
struct Features {
    sessions: bool,
    films: bool,
    panel: Panel,
}

#[derive(Deserialize)]
#[serde(default)]
struct Panel {
    browser: bool,
}

#[derive(Deserialize)]
#[serde(default)]
struct Appearance {
    board_view: View,
}

impl Default for McpTable {
    fn default() -> Self {
        Self {
            serve: true,
            write: false,
            delete: false,
        }
    }
}

impl Default for BrowserTable {
    fn default() -> Self {
        Self {
            agents_read: true,
            agents_act: true,
        }
    }
}

impl Default for Features {
    fn default() -> Self {
        Self {
            sessions: true,
            films: false,
            panel: Panel::default(),
        }
    }
}

impl Default for Panel {
    fn default() -> Self {
        Self { browser: true }
    }
}

impl Default for Appearance {
    fn default() -> Self {
        Self {
            board_view: BOARD_VIEW,
        }
    }
}

impl Listed {
    pub(crate) fn read() -> Self {
        config::read_toml(path().ok())
    }
}

impl File {
    /// The file as it stands; the defaults where it is missing or does not
    /// read.
    pub(crate) fn read() -> Self {
        config::read_toml(path().ok())
    }

    pub(crate) fn mcp(&self) -> Mcp {
        Mcp {
            serve: self.mcp.serve,
            write: self.mcp.write,
            delete: self.mcp.delete,
            browser_read: self.browser.agents_read,
            browser_act: self.browser.agents_act,
        }
    }

    pub(crate) fn gates(&self) -> Gates {
        Gates {
            sessions: self.features.sessions,
            browser: self.features.panel.browser,
            films: self.features.films,
        }
    }

    pub(crate) fn board_view(&self) -> View {
        self.appearance.board_view
    }

    /// The watches' bounce, in milliseconds.
    pub(crate) fn watch_bounce(&self) -> u64 {
        self.watch_bounce.unwrap_or(watch::BOUNCE)
    }
}

impl Mcp {
    /// Write every key of `self` that differs from `before`.
    pub(crate) fn write(&self, before: &Self) -> Result<()> {
        let keys = [
            ("mcp", "serve", self.serve, before.serve),
            ("mcp", "write", self.write, before.write),
            ("mcp", "delete", self.delete, before.delete),
            (
                "browser",
                "agents_read",
                self.browser_read,
                before.browser_read,
            ),
            (
                "browser",
                "agents_act",
                self.browser_act,
                before.browser_act,
            ),
        ];
        edit(|doc| {
            let mut changed = false;
            for (name, key, now, was) in keys {
                if now != was {
                    table(doc, name)?[key] = toml_edit::value(now);
                    changed = true;
                }
            }
            Ok(changed)
        })
    }
}

//! The apps the user's servers offer to open by hand, as each server last
//! listed them, and what each answered when it was last opened. Kept on disk,
//! so naming them connects to nothing.

use crate::config;
use anyhow::Result;
use artifact::{fs, session::chat::AppCall};
use protocol::app::App;
use serde::{Deserialize, Serialize};
use std::{collections::BTreeMap, path::PathBuf};

/// Under the data directory. Readable by its owner alone.
const FILE: &str = "mcp-apps.json";

#[derive(Default, Serialize, Deserialize)]
struct Offered {
    apps: Vec<App>,
    /// What the last call that opened each app came to, by its tool.
    #[serde(default)]
    opened: BTreeMap<String, AppCall>,
}

/// By the server's name.
#[derive(Default, Serialize, Deserialize)]
#[serde(transparent)]
pub(super) struct Entries(BTreeMap<String, Offered>);

impl Entries {
    fn path() -> Result<PathBuf> {
        Ok(config::data_dir()?.join(FILE))
    }

    pub(super) fn read() -> Self {
        Self::path()
            .ok()
            .and_then(|path| std::fs::read(path).ok())
            .and_then(|body| serde_json::from_slice(&body).ok())
            .unwrap_or_default()
    }

    fn save(&self) {
        let written = Self::path().and_then(|path| {
            fs::save_private(&path, serde_json::to_vec(self)?)?;
            Ok(())
        });
        if let Err(why) = written {
            eprintln!("cydonia: keeping the apps of MCP servers: {why:#}");
        }
    }

    pub(super) fn apps(&self, server: &str) -> &[App] {
        self.0.get(server).map_or(&[], |held| &held.apps)
    }

    /// Take `apps` as all `server` offers. Answers whether that changed.
    pub(super) fn note(&mut self, server: &str, apps: Vec<App>) -> bool {
        if self.apps(server) == apps {
            return false;
        }
        let held = self.0.entry(server.to_owned()).or_default();
        held.opened
            .retain(|tool, _| apps.iter().any(|app| app.tool == *tool));
        held.apps = apps;
        self.save();
        true
    }

    /// What opening `tool` of `server` last came to.
    pub(super) fn opened(&self, server: &str, tool: &str) -> Option<&AppCall> {
        self.0.get(server)?.opened.get(tool)
    }

    /// Keep `call` as what opening its app last came to.
    pub(super) fn keep(&mut self, call: &AppCall) {
        if let Some(held) = self.0.get_mut(&call.server) {
            held.opened.insert(call.tool.clone(), call.clone());
            self.save();
        }
    }

    /// Forget what `server` answered whoever was signed in to it.
    pub(super) fn close(&mut self, server: &str) {
        if let Some(held) = self.0.get_mut(server)
            && !held.opened.is_empty()
        {
            held.opened.clear();
            self.save();
        }
    }

    /// Forget all of `server`'s.
    pub(super) fn forget(&mut self, server: &str) {
        if self.0.remove(server).is_some() {
            self.save();
        }
    }
}

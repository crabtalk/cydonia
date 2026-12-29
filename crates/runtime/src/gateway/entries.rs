//! The apps the user's servers have, as each server last listed its pages, and
//! what each page answered when it was last opened. Kept on disk, so naming
//! them connects to nothing.

use crate::{config, gateway::Place};
use anyhow::Result;
use artifact::{fs, session::chat::AppCall};
use protocol::app::App;
use serde::{Deserialize, Serialize};
use std::{collections::BTreeMap, path::PathBuf};

/// Under the data directory. Readable by its owner alone.
const FILE: &str = "mcp-apps.json";

#[derive(Default, Serialize, Deserialize)]
struct Offered {
    app: Option<App>,
    /// What the last call that opened each page came to, by its tool.
    #[serde(default)]
    opened: BTreeMap<String, AppCall>,
}

/// By the server's name.
#[derive(Default, Serialize, Deserialize)]
#[serde(transparent)]
pub(super) struct Entries(BTreeMap<String, Offered>);

/// Drop what the page of `call`, which a tab showed, saved.
fn drop_place(call: &AppCall) {
    if let Ok(place) = Place::of(None, &call.server, &call.id) {
        let _ = place.save(None);
    }
}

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

    pub(super) fn app(&self, server: &str) -> Option<&App> {
        self.0.get(server)?.app.as_ref()
    }

    /// Take `app` as what `server` has now. Answers whether that changed.
    pub(super) fn note(&mut self, server: &str, app: Option<App>) -> bool {
        if self.app(server) == app.as_ref() {
            return false;
        }
        let held = self.0.entry(server.to_owned()).or_default();
        let pages = app.as_ref().map_or(&[][..], |app| &app.pages);
        for (_, call) in held
            .opened
            .extract_if(.., |tool, _| pages.iter().all(|page| page.tool != *tool))
        {
            drop_place(&call);
        }
        held.app = app;
        self.save();
        true
    }

    /// What opening `tool` of `server` last came to.
    pub(super) fn opened(&self, server: &str, tool: &str) -> Option<&AppCall> {
        self.0.get(server)?.opened.get(tool)
    }

    /// Keep `call` as what opening its page last came to.
    pub(super) fn keep(&mut self, call: &AppCall) {
        if let Some(held) = self.0.get_mut(&call.server) {
            if let Some(last) = held.opened.insert(call.tool.clone(), call.clone()) {
                drop_place(&last);
            }
            self.save();
        }
    }

    /// Forget what `server` answered whoever was signed in to it.
    pub(super) fn close(&mut self, server: &str) {
        if let Some(held) = self.0.get_mut(server)
            && !held.opened.is_empty()
        {
            held.opened.clear();
            Place::drop_tabs(server);
            self.save();
        }
    }

    /// Forget all of `server`'s, what its pages saved in sessions included.
    pub(super) fn forget(&mut self, server: &str) {
        Place::drop_server(server);
        if self.0.remove(server).is_some() {
            self.save();
        }
    }
}

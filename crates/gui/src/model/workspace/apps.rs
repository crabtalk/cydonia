//! The apps this machine's MCP servers offer. An app belongs to no project: the
//! workspace holds every one.
//!
//! A continuation of [`Workspace`]'s one `impl`, which is why it opens on
//! `use super::*`: these methods work on the same struct and reach the same
//! names as the rest of it.
use super::*;
use crate::model::served::{self, ServedApp};
use protocol::app;

impl Workspace {
    pub(super) fn apply_app(&mut self, event: app::Event, cx: &mut Context<Self>) {
        if !served::SHOWN {
            return;
        }
        match event {
            app::Event::Listed(apps) => self.serve_apps(apps, cx),
            app::Event::Changed(server) => {
                for held in self.served.iter().filter(|held| held.app.server == server) {
                    held.run.update(cx, |run, cx| run.outdate(cx));
                }
            }
            _ => {}
        }
    }

    /// Take `apps` as all this machine's MCP servers offer, keeping what is
    /// open of those still there.
    pub(super) fn serve_apps(&mut self, apps: Vec<app::App>, cx: &mut Context<Self>) {
        let mut held = std::mem::take(&mut self.served);
        self.served = apps
            .into_iter()
            .map(|app| {
                let id = ServedApp::id_of(&app);
                match held.iter().position(|held| held.id == id) {
                    Some(ix) => {
                        let held = held.swap_remove(ix);
                        ServedApp { app, ..held }
                    }
                    None => ServedApp::new(app, cx),
                }
            })
            .collect();
        if !held.is_empty() {
            self.prune_spaces(cx);
        }
        cx.notify();
    }

    /// The app `id` of an MCP server's.
    pub fn served(&self, id: &str) -> Option<&ServedApp> {
        self.served.iter().find(|held| held.id == id)
    }

    /// What the app `id` is called, where it is listed.
    pub fn app_label(&self, id: &str) -> Option<String> {
        Some(self.served(id)?.app.title.clone())
    }
}

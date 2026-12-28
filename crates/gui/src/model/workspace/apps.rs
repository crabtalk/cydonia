//! The apps this machine's MCP servers have. An app belongs to no project: the
//! workspace holds every one.
//!
//! A continuation of [`Workspace`]'s one `impl`, which is why it opens on
//! `use super::*`: these methods work on the same struct and reach the same
//! names as the rest of it.
use super::*;
use crate::model::{
    pages::Pages,
    served::{self, ServedApp, ServedPage},
};
use protocol::app;

impl Workspace {
    pub(super) fn apply_app(
        &mut self,
        machine: Machine,
        event: app::Event,
        cx: &mut Context<Self>,
    ) {
        match &event {
            app::Event::Listed(_) => Pages::forget_all(machine, cx),
            app::Event::Changed(server) => Pages::forget(machine, server, cx),
            _ => {}
        }
        if !served::SHOWN || machine != Machine::Local {
            return;
        }
        match event {
            app::Event::Listed(apps) => self.serve_apps(apps, cx),
            app::Event::Changed(server) => {
                let held = self.served.iter().filter(|app| app.server == server);
                for page in held.flat_map(|app| &app.pages) {
                    page.run.update(cx, |run, cx| run.outdate(cx));
                }
            }
            _ => {}
        }
    }

    /// Take `apps` as all this machine's MCP servers have, keeping what is open
    /// of those still there.
    pub(super) fn serve_apps(&mut self, apps: Vec<app::App>, cx: &mut Context<Self>) {
        let mut held = std::mem::take(&mut self.served);
        let opened = |served: &[ServedApp]| -> Vec<String> {
            served
                .iter()
                .flat_map(|app| &app.pages)
                .filter(|page| page.screen.direct)
                .map(|page| page.id.clone())
                .collect()
        };
        let before = opened(&held);
        self.served = apps
            .into_iter()
            .map(|app| {
                let at = held.iter().position(|held| held.server == app.server);
                ServedApp::new(app, at.map(|ix| held.swap_remove(ix)), cx)
            })
            .collect();
        let now = opened(&self.served);
        if before.iter().any(|id| !now.contains(id)) {
            self.prune_spaces(cx);
        }
        cx.notify();
    }

    /// The app of the MCP server named `server`.
    pub fn served(&self, server: &str) -> Option<&ServedApp> {
        self.served.iter().find(|app| app.server == server)
    }

    /// The page `id`, and the app it is of.
    pub fn app_page(&self, id: &str) -> Option<(&ServedApp, &ServedPage)> {
        self.served.iter().find_map(|app| {
            let page = app.pages.iter().find(|page| page.id == id)?;
            Some((app, page))
        })
    }

    /// Whether the user may open the page `id` in a tab.
    pub fn opens_app(&self, id: &str) -> bool {
        self.app_page(id)
            .is_some_and(|(_, page)| page.screen.direct)
    }

    /// What the page `id` is called, where it is listed.
    pub fn app_label(&self, id: &str) -> Option<String> {
        Some(self.app_page(id)?.1.screen.title.clone())
    }

    /// Whether the sidebar hides the pages of `server`'s app.
    pub fn app_folded(&self, server: &str) -> bool {
        self.folded_apps.contains(server)
    }

    /// Hide the pages of `server`'s app in the sidebar, or show them again.
    pub fn toggle_app(&mut self, server: &str, cx: &mut Context<Self>) {
        if !self.folded_apps.remove(server) {
            self.folded_apps.insert(server.to_owned());
        }
        self.save();
        cx.notify();
    }
}

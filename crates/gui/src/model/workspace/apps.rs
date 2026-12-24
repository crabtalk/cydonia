//! The apps on this machine. An app belongs to no project: the workspace holds
//! every one, and developer mode decides which of them are listed and opened.
//!
//! A continuation of [`Workspace`]'s one `impl`, which is why it opens on
//! `use super::*`: these methods work on the same struct and reach the same
//! names as the rest of it.
use super::*;
use crate::model::apps::{
    HeldApp, Origin, Program,
    served::{self, ServedApp},
};
use protocol::apps;

/// What marks an app built on this machine.
const LOCAL: &str = "Local";

impl Workspace {
    /// Re-list the apps, keeping the program of every app still there.
    pub fn reload_apps(&mut self, cx: &mut Context<Self>) {
        let mut held: HashMap<String, HeldApp> = self
            .apps
            .drain(..)
            .map(|held| (held.id.clone(), held))
            .collect();
        self.apps = Origin::list()
            .into_iter()
            .map(|origin| match held.remove(origin.id()) {
                Some(kept) => {
                    kept.program
                        .update(cx, |program, cx| program.adopt(origin, cx));
                    kept
                }
                None => HeldApp::new(origin, cx),
            })
            .collect();
        if !held.is_empty() {
            self.prune_spaces(cx);
        }
        cx.notify();
    }

    /// The apps listed and opened: every one, or with developer mode off,
    /// the installed ones.
    pub fn listed_apps(&self, cx: &App) -> impl Iterator<Item = &HeldApp> {
        let developer = self.settings.developer_mode;
        self.apps
            .iter()
            .filter(move |held| developer || !held.program.read(cx).local())
    }

    /// Take `apps` as all this machine's MCP servers offer and has loaded,
    /// keeping what is open of those still there.
    pub(super) fn serve_apps(&mut self, apps: Vec<protocol::app::App>, cx: &mut Context<Self>) {
        if !served::SHOWN {
            return;
        }
        let mut held = std::mem::take(&mut self.served);
        self.served = apps
            .into_iter()
            .map(|app| {
                let id = ServedApp::id_of(&app);
                match held.iter().position(|held| held.id == id) {
                    Some(ix) => {
                        let held = held.swap_remove(ix);
                        held.run.update(cx, |run, cx| run.listed(app.clone(), cx));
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

    /// List the app in `folder`, and answer its id.
    pub fn load_app(
        &mut self,
        folder: std::path::PathBuf,
        cx: &mut Context<Self>,
    ) -> Task<Result<String, String>> {
        if !served::SHOWN {
            let why = "Cydonia has no web view on Linux to show an app in.";
            return Task::ready(Err(why.to_owned()));
        }
        self.call(Machine::Local, apps::Request::load { folder }, cx)
            .answered(self, cx, |_, answer, _| match answer {
                apps::Response::load(loaded) => {
                    loaded.map(|server| ServedApp::id_of_loaded(&server))
                }
                _ => Err("it was not answered".to_owned()),
            })
    }

    /// Forget the loaded app `id`. Its folder stays.
    pub fn unload_app(&mut self, id: &str, cx: &mut Context<Self>) {
        let Some(server) = self.served(id).map(|held| held.app.server.clone()) else {
            return;
        };
        self.call(Machine::Local, apps::Request::unload { server }, cx)
            .detach();
    }

    /// What the app `id` is called, where it is listed.
    pub fn app_label(&self, id: &str, cx: &App) -> Option<String> {
        self.served(id)
            .map(|held| held.app.title.clone())
            .or_else(|| Some(self.program(id, cx)?.read(cx).label()))
    }

    /// What tells the app `id` from others of its name: the server it is of,
    /// or that it is built on this machine.
    pub fn app_badge(&self, id: &str, cx: &App) -> Option<String> {
        self.served(id)
            .map(|held| match held.app.local {
                Some(_) => LOCAL.to_owned(),
                None => held.app.server.clone(),
            })
            .or_else(|| {
                let local = self.program(id, cx)?.read(cx).local();
                local.then(|| LOCAL.to_owned())
            })
    }

    /// The ids of the apps listed.
    pub fn app_ids(&self, cx: &App) -> Vec<String> {
        let served = self.served.iter().map(|held| held.id.clone());
        served
            .chain(self.listed_apps(cx).map(|held| held.id.clone()))
            .collect()
    }

    /// The program of the app `id`, where it is listed.
    pub fn program(&self, id: &str, cx: &App) -> Option<&bezel::gpui::Entity<Program>> {
        self.listed_apps(cx)
            .find(|held| held.id == id)
            .map(|held| &held.program)
    }

    /// Every app's program, which what lists apps observes.
    pub fn programs(&self) -> impl Iterator<Item = &bezel::gpui::Entity<Program>> {
        self.apps.iter().map(|held| &held.program)
    }

    /// An app was recorded: watch the apps again, so a folder loaded is
    /// among them, and re-list them.
    pub fn app_recorded(&mut self, cx: &mut Context<Self>) {
        self.apps_watch = Some(Watch::apps(cx));
        self.reload_apps(cx);
    }

    /// The apps named moved: re-list them, and build again each of the named
    /// ones a view runs.
    pub fn apps_changed(&mut self, ids: &[String], cx: &mut Context<Self>) {
        self.reload_apps(cx);
        for held in &self.apps {
            if ids.contains(&held.id) {
                held.program.update(cx, |program, cx| program.changed(cx));
            }
        }
    }

    /// Forget the app `id`: its build stops, and its record and its own
    /// things go.
    pub fn delete_app(&mut self, id: &str, cx: &mut Context<Self>) -> anyhow::Result<()> {
        let Some(held) = self.apps.iter().find(|held| held.id == id) else {
            return Ok(());
        };
        held.program.update(cx, |program, _| program.stop());
        held.program.read(cx).origin.remove()?;
        self.reload_apps(cx);
        Ok(())
    }

    /// Switch developer mode. Loaded apps stay held either way: off, they are
    /// not listed or opened.
    pub fn set_developer_mode(&mut self, on: bool, cx: &mut Context<Self>) {
        if settings::set_developer_mode(on).is_err() {
            return;
        }
        self.settings.developer_mode = on;
        cx.notify();
    }
}

//! The apps this machine's MCP servers offer and those loaded from a folder. An
//! app belongs to no project: the workspace holds every one.
//!
//! A continuation of [`Workspace`]'s one `impl`, which is why it opens on
//! `use super::*`: these methods work on the same struct and reach the same
//! names as the rest of it.
use super::*;
use crate::model::served::{self, ServedApp};
use protocol::apps;

impl Workspace {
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
    pub fn app_label(&self, id: &str) -> Option<String> {
        Some(self.served(id)?.app.title.clone())
    }
}

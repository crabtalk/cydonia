//! The pages of the user's MCP servers, and their requests:
//! `protocol::apps`, answered through the gateway's connections.

use crate::{Runtime, agent::acp, gateway::Gateway};
use protocol::{
    app::{App, Event},
    apps::Handler,
};
use rmcp::ErrorData;
use serde_json::Value;
use std::path::PathBuf;

impl Runtime {
    /// Hand the event `answer` comes to, to the next poll.
    fn answer_app(&self, answer: impl Future<Output = Event> + Send + 'static) {
        let (sender, wake) = (self.paged_apps.sender.clone(), self.paged_apps.wake.clone());
        acp::runtime().spawn(async move {
            let _ = sender.send(answer.await);
            wake.notify_one();
        });
    }

    /// The apps this machine's servers offer to open, as last listed,
    /// and those loaded from a folder.
    pub fn apps(&self) -> Vec<App> {
        Gateway::get().apps()
    }

    /// Put what the servers answered in the outbox, and the apps they offer
    /// where those may have changed.
    pub(crate) fn take_apps(&mut self) {
        let listed = Gateway::get().listed();
        if std::mem::replace(&mut self.apps_listed, listed) != listed {
            self.outbox.apps.push(Event::Listed(self.apps()));
        }
        self.outbox.apps.extend(self.paged_apps.take());
    }
}

impl Handler for Runtime {
    fn load(&mut self, folder: PathBuf) -> Result<String, String> {
        let loaded = Gateway::get().load(&folder);
        self.take_apps();
        loaded.map_err(|why| format!("{why:#}"))
    }

    fn unload(&mut self, server: String) -> Result<(), String> {
        let unloaded = Gateway::get().unload(&server);
        self.take_apps();
        unloaded.map_err(|why| format!("{why:#}"))
    }

    fn open(&mut self, server: String, tool: String, ticket: u64) {
        self.answer_app(async move {
            let call = Gateway::get().open_app(&server, &tool).await;
            Event::Opened { ticket, call }
        });
    }

    fn kept(&mut self, server: String, tool: String, ticket: u64) {
        let call = Gateway::get().opened(&server, &tool);
        self.outbox.apps.push(Event::Kept { ticket, call });
    }

    fn page(&mut self, server: String, project: Option<PathBuf>, uri: String, ticket: u64) {
        self.answer_app(async move {
            let page = match Gateway::get().link(&server, project.as_deref()).await {
                Ok(link) => link.page(&uri).await,
                Err(refused) => Err(refused.to_string()),
            };
            Event::Page { ticket, page }
        });
    }

    fn request(
        &mut self,
        server: String,
        project: Option<PathBuf>,
        method: String,
        params: String,
        ticket: u64,
    ) {
        self.answer_app(async move {
            let answer = async {
                let params: Value = serde_json::from_str(&params)
                    .map_err(|why| ErrorData::invalid_params(why.to_string(), None))?;
                Gateway::get()
                    .link(&server, project.as_deref())
                    .await
                    .map_err(|refused| ErrorData::internal_error(refused.to_string(), None))?
                    .request(&method, params)
                    .await
            }
            .await;
            Event::Answered {
                ticket,
                answer: answer
                    .map(|result| result.to_string())
                    .map_err(|error| serde_json::json!(error).to_string()),
            }
        });
    }

    fn snapshot(&mut self) {}
}

//! The pages of the user's MCP servers, and their requests:
//! `protocol::apps`, answered through the gateway's connections.

use crate::{
    Runtime,
    agent::acp,
    gateway::{Gateway, Place},
};
use anyhow::Context as _;
use artifact::project::Project as _;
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

    /// Where call `call` of `server`, in `session` or in a tab, keeps its
    /// place.
    fn place(&self, session: Option<u64>, server: &str, call: &str) -> anyhow::Result<Place> {
        let Some(session) = session else {
            return Place::of(None, server, call);
        };
        let state = self.session(session).context("the session is gone")?;
        let record = state.record.as_deref().context("the session is not kept")?;
        Place::of(Some((&state.cwd, record)), server, call)
    }

    /// The apps this machine's servers have, as last listed.
    pub fn apps(&self) -> Vec<App> {
        Gateway::get().apps()
    }

    /// Put what the servers answered in the outbox, and the apps they have
    /// where those may have changed.
    pub(crate) fn take_apps(&mut self) {
        let listed = Gateway::get().listed();
        if std::mem::replace(&mut self.apps_listed, listed) != listed {
            self.outbox.apps.push(Event::Listed(self.apps()));
        }
        let changed = Gateway::get().take_changed();
        self.outbox
            .apps
            .extend(changed.into_iter().map(Event::Changed));
        self.outbox.apps.extend(self.paged_apps.take());
    }
}

impl Handler for Runtime {
    fn open(&mut self, server: String, tool: String, again: bool, ticket: u64) {
        self.answer_app(async move {
            let call = Gateway::get().open_app(&server, &tool, again).await;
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

    fn data(&mut self, session: u64, call: String, ticket: u64) {
        let (sender, wake) = (self.paged_apps.sender.clone(), self.paged_apps.wake.clone());
        let filed = self
            .sessions
            .get(&session)
            .and_then(|held| Some((held.store(), held.state.record.clone()?)));
        // On the writer, after the write of a call just made.
        self.writer.queue(move || {
            let data = match filed {
                Some((store, record)) => store
                    .app_data(&record, &call)
                    .map_err(|why| format!("what its tool answered cannot be read: {why}")),
                None => Err("the session is gone".to_owned()),
            };
            let _ = sender.send(Event::Data { ticket, data });
            wake.notify_one();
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

    fn placed(&mut self, session: Option<u64>, server: String, call: String, ticket: u64) {
        let state = self
            .place(session, &server, &call)
            .and_then(|place| place.read())
            .map_err(|why| format!("{why:#}"));
        self.outbox.apps.push(Event::Placed { ticket, state });
    }

    fn save_place(
        &mut self,
        session: Option<u64>,
        server: String,
        call: String,
        state: Option<String>,
        ticket: u64,
    ) {
        let saved = self
            .place(session, &server, &call)
            .and_then(|place| place.save(state.as_deref()))
            .map_err(|why| format!("{why:#}"));
        self.outbox.apps.push(Event::PlaceSaved { ticket, saved });
    }

    fn snapshot(&mut self) {}
}

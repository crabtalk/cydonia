//! The pages of the user's MCP servers, and their requests:
//! `protocol::apps`, answered through the gateway's connections.

use crate::{Runtime, agent::acp, gateway::Gateway};
use protocol::{app::Event, apps::Handler};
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

    /// Put what the servers answered in the outbox.
    pub(crate) fn take_apps(&mut self) {
        self.outbox.apps.extend(self.paged_apps.take());
    }
}

impl Handler for Runtime {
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

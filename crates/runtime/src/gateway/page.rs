//! A server's `ui://` pages, and the requests they make of it.

use crate::gateway::{
    link::{self, Link, PAGE, Ui},
    proxy,
};
use artifact::session::chat::AppCall;
use base64::{Engine as _, prelude::BASE64_STANDARD};
use protocol::app::{Page, Reach, Screen, Unopened};
use rmcp::{
    ErrorData,
    model::{
        CallToolRequest, CallToolRequestParams, CallToolResponse, CallToolResult, ClientRequest,
        PaginatedRequestParams, ReadResourceRequestParams, ResourceContents, Tool,
    },
    service::ServiceError,
};
use serde::{Serialize, de::DeserializeOwned};
use serde_json::{Value, json};
use std::sync::atomic::Ordering;

/// JSON-RPC's code for a method the receiver does not have.
const NO_METHOD: i32 = -32601;

/// The domains `csp` lists under `key`.
fn domains(csp: Option<&Value>, key: &str) -> Vec<String> {
    csp.and_then(|csp| csp.get(key))
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .map(str::to_owned)
        .collect()
}

fn read<T: DeserializeOwned>(params: Value) -> Result<T, ErrorData> {
    serde_json::from_value(params).map_err(|why| ErrorData::invalid_params(why.to_string(), None))
}

fn written(answer: impl Serialize) -> Result<Value, ErrorData> {
    serde_json::to_value(answer).map_err(|why| ErrorData::internal_error(why.to_string(), None))
}

/// The pages `tools` open, each named by one tool: the first the user may open
/// it with, else the first an agent may.
pub(super) fn screens(tools: &[Tool]) -> Vec<Screen> {
    let mut pages: Vec<(String, Screen)> = Vec::new();
    for tool in tools {
        let ui = Ui::from(tool);
        let Some(page) = ui.page.filter(|_| ui.global || ui.model) else {
            continue;
        };
        let screen = Screen {
            tool: tool.name.to_string(),
            title: link::title(tool),
            direct: ui.global,
        };
        match pages.iter_mut().find(|(at, _)| *at == page) {
            Some((_, held)) if screen.direct && !held.direct => *held = screen,
            Some(_) => {}
            None => pages.push((page, screen)),
        }
    }
    pages.into_iter().map(|(_, screen)| screen).collect()
}

impl Link {
    /// The page `uri` names.
    pub(crate) async fn page(&self, uri: &str) -> Result<Page, String> {
        let read = self
            .client
            .read_resource(ReadResourceRequestParams::new(uri))
            .await
            .map_err(|why| self.error(why).message.into_owned())?;
        let content = read
            .contents
            .into_iter()
            .next()
            .ok_or_else(|| format!("{} sent no page", self.server.name))?;
        let (html, mime, meta) = match content {
            ResourceContents::TextResourceContents {
                text,
                mime_type,
                meta,
                ..
            } => (text, mime_type, meta),
            ResourceContents::BlobResourceContents {
                blob,
                mime_type,
                meta,
                ..
            } => {
                let html = BASE64_STANDARD
                    .decode(blob)
                    .map_err(|why| why.to_string())
                    .and_then(|bytes| String::from_utf8(bytes).map_err(|why| why.to_string()))
                    .map_err(|why| format!("{}'s page cannot be read: {why}", self.server.name))?;
                (html, mime_type, meta)
            }
            _ => return Err(format!("{} sent no page", self.server.name)),
        };
        let is_page = mime.as_deref().is_some_and(|mime| {
            mime.split(';')
                .map(str::trim)
                .eq(PAGE.split(';').map(str::trim))
        });
        if !is_page {
            return Err(format!(
                "what {} sent is not an app's page",
                self.server.name
            ));
        }
        let ui = meta.as_ref().and_then(|meta| meta.get("ui"));
        let csp = ui.and_then(|ui| ui.get("csp"));
        Ok(Page {
            html,
            reach: Reach {
                connect: domains(csp, "connectDomains"),
                resource: domains(csp, "resourceDomains"),
                frame: domains(csp, "frameDomains"),
                base: domains(csp, "baseUriDomains"),
            },
            border: ui
                .and_then(|ui| ui.get("prefersBorder"))
                .and_then(Value::as_bool),
        })
    }

    /// Call the tool `name` for the user to open its page.
    pub(crate) async fn open_app(&self, name: &str) -> Result<AppCall, Unopened> {
        // Listed again: a server deployed since names another page.
        let tools = self.tools().await?;
        let tool = tools
            .iter()
            .find(|tool| tool.name == name && Ui::from(*tool).global)
            .ok_or_else(|| Unopened::Failed(format!("{} no longer offers it", self.server.name)))?;
        let call = CallToolRequestParams::new(name.to_owned()).with_arguments(Default::default());
        let result =
            self.run(call)
                .await
                .map_err(|error| match self.refused.load(Ordering::Relaxed) {
                    true => Unopened::SignIn,
                    false => Unopened::Failed(error.message.into_owned()),
                })?;
        self.shown(tool, None, &result).ok_or_else(|| {
            let said: Vec<_> = result
                .content
                .iter()
                .filter_map(|block| Some(block.as_text()?.text.as_str()))
                .collect();
            Unopened::Failed(match result.is_error == Some(true) && !said.is_empty() {
                true => said.join("\n"),
                false => format!("{} answered nothing a page can show", self.server.name),
            })
        })
    }

    async fn run(&self, call: CallToolRequestParams) -> Result<CallToolResult, ErrorData> {
        let answer = self
            .client
            .send_request(ClientRequest::CallToolRequest(CallToolRequest::new(call)))
            .await
            .map_err(|why| self.error(why))?;
        match self.answered(answer)? {
            CallToolResponse::Complete(result) => Ok(result),
            _ => Err(self.error(ServiceError::UnexpectedResponse)),
        }
    }

    /// Answer a page's request `method`, passing it to the server where it is
    /// one a page may make.
    pub(crate) async fn request(&self, method: &str, params: Value) -> Result<Value, ErrorData> {
        let failed = |why: ServiceError| self.error(why);
        match method {
            "ping" => Ok(json!({})),
            "tools/call" => self.call(read(params)?).await,
            "resources/read" => {
                let mut asked: ReadResourceRequestParams = read(params)?;
                asked.meta = asked.meta.as_ref().and_then(proxy::passed);
                written(self.client.read_resource(asked).await.map_err(failed)?)
            }
            "resources/list" => {
                let page = page_of(params)?;
                written(self.client.list_resources(page).await.map_err(failed)?)
            }
            "resources/templates/list" => {
                let page = page_of(params)?;
                let listed = self.client.list_resource_templates(page).await;
                written(listed.map_err(failed)?)
            }
            "prompts/list" => {
                let page = page_of(params)?;
                written(self.client.list_prompts(page).await.map_err(failed)?)
            }
            _ => Err(ErrorData::new(
                rmcp::model::ErrorCode(NO_METHOD),
                format!("{method} is not something a page may ask"),
                None,
            )),
        }
    }

    /// Make a page's call of a tool, which the server must let its pages call.
    async fn call(&self, mut call: CallToolRequestParams) -> Result<Value, ErrorData> {
        let tool = self
            .tool(&call.name)
            .await
            .map_err(|refused| ErrorData::internal_error(refused.to_string(), None))?;
        if !tool.is_some_and(|tool| Ui::from(&tool).app) {
            return Err(ErrorData::invalid_params(
                format!("{} is not a tool this page may call", call.name),
                None,
            ));
        }
        call.meta = call.meta.as_ref().and_then(proxy::passed);
        written(self.run(call).await?)
    }
}

/// The page of a listing `params` ask for.
fn page_of(params: Value) -> Result<Option<PaginatedRequestParams>, ErrorData> {
    let page: Option<PaginatedRequestParams> = read(params)?;
    Ok(page.map(proxy::bare))
}

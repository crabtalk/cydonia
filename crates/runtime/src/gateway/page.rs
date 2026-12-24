//! A server's `ui://` pages, and the requests they make of it.

use crate::gateway::{
    link::{Link, PAGE, Ui},
    proxy,
};
use base64::{Engine as _, prelude::BASE64_STANDARD};
use protocol::app::{Page, Reach};
use rmcp::{
    ErrorData,
    model::{
        CallToolRequest, CallToolRequestParams, CallToolResponse, ClientRequest,
        PaginatedRequestParams, ReadResourceRequestParams, ResourceContents,
    },
    service::ServiceError,
};
use serde::{Serialize, de::DeserializeOwned};
use serde_json::{Value, json};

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
        let answer = self
            .client
            .send_request(ClientRequest::CallToolRequest(CallToolRequest::new(call)))
            .await
            .map_err(|why| self.error(why))?;
        match self.answered(answer)? {
            CallToolResponse::Complete(result) => written(result),
            _ => Err(self.error(ServiceError::UnexpectedResponse)),
        }
    }
}

/// The page of a listing `params` ask for.
fn page_of(params: Value) -> Result<Option<PaginatedRequestParams>, ErrorData> {
    let page: Option<PaginatedRequestParams> = read(params)?;
    Ok(page.map(proxy::bare))
}

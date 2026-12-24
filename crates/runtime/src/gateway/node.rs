//! One service of the local `crab node`, as the MCP server CrabTalk Cloud
//! makes of it: its public tools by name, each with its page, and the pages.
//! The node's own `/mcp` lists none of these.

use crate::gateway::link::PAGE;
use reqwest::{Client, RequestBuilder};
use rmcp::{
    ErrorData, RoleServer, ServerHandler,
    model::{
        CallToolRequestParams, CallToolResponse, CallToolResult, ContentBlock, ListToolsResult,
        PaginatedRequestParams, ReadResourceRequestParams, ReadResourceResponse,
        ReadResourceResult, ServerCapabilities, ServerConfig, Tool,
    },
    service::RequestContext,
};
use serde::Deserialize;
use serde_json::{Value, json};

/// The header naming who calls. A public tool refuses a call without one.
const CALLER: &str = "x-berm-caller";
/// The caller `crab call` makes its calls as.
const LOCAL: &str = r#"{"id":"local"}"#;
/// How much of an image's digest its pages' addresses carry.
const DIGEST: usize = 12;

/// A service the node runs.
#[derive(Clone)]
pub(super) struct Served {
    /// Its address on the node's API.
    pub url: String,
    pub service: String,
    /// Its image's, in hex.
    pub digest: String,
}

/// What the node says of a service.
#[derive(Deserialize)]
struct Idl {
    digest: String,
    #[serde(default)]
    ui: Vec<View>,
    tools: Vec<Spec>,
}

#[derive(Deserialize)]
struct View {
    name: String,
    #[serde(default)]
    csp: Csp,
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct Csp {
    connect_domains: Vec<String>,
    resource_domains: Vec<String>,
    frame_domains: Vec<String>,
    base_uri_domains: Vec<String>,
}

#[derive(Deserialize)]
struct Spec {
    name: String,
    title: Option<String>,
    #[serde(default)]
    description: String,
    parameters: Value,
    returns: Option<Value>,
    #[serde(default)]
    query: bool,
    #[serde(default)]
    public: bool,
    #[serde(default)]
    socket: bool,
    /// Its page's name.
    ui: Option<String>,
}

/// What a call came to.
#[derive(Deserialize)]
#[serde(rename_all = "snake_case")]
enum Output {
    Done(String),
    Failed(String),
}

#[derive(Clone)]
pub(super) struct Node {
    served: Served,
    http: Client,
}

/// What the node answered `request`, or what it said of why not.
async fn answered(request: RequestBuilder) -> Result<String, String> {
    let said = |why: reqwest::Error| format!("the local crab node did not answer: {why}");
    let response = request.send().await.map_err(said)?;
    let status = response.status();
    let body = response.text().await.map_err(said)?;
    if status.is_success() {
        return Ok(body);
    }
    Err(serde_json::from_str::<Value>(&body)
        .ok()
        .and_then(|body| Some(body.get("error")?.as_str()?.to_owned()))
        .unwrap_or_else(|| format!("the local crab node answered {status}")))
}

fn read<T: serde::de::DeserializeOwned>(body: &str) -> Result<T, String> {
    serde_json::from_str(body)
        .map_err(|why| format!("the local crab node's answer does not read: {why}"))
}

fn failed(why: String) -> ErrorData {
    ErrorData::internal_error(why, None)
}

impl Served {
    /// `service` as the node at `host` runs it now.
    pub(super) async fn find(host: &str, service: String) -> Result<Self, String> {
        let url = format!("{host}/services/local/{service}");
        let digest = String::new();
        let mut served = Self {
            url,
            service,
            digest,
        };
        served.digest = Node::new(served.clone()).idl().await?.digest;
        Ok(served)
    }

    /// The address of its page `view`.
    fn page(&self, view: &str) -> String {
        let digest = self.digest.get(..DIGEST).unwrap_or(&self.digest);
        format!("ui://{}/{digest}/{view}", self.service)
    }
}

impl Spec {
    fn tool(self, served: &Served) -> Result<Tool, String> {
        let mut meta = json!({});
        if let Some(view) = &self.ui {
            meta["ui"] = json!({ "resourceUri": served.page(view) });
            if self.query {
                meta["ui"]["entrypoints"] = json!([{ "type": "global" }, { "type": "thread" }]);
            }
        }
        let mut tool = json!({
            "name": self.name,
            "description": self.description,
            "inputSchema": self.parameters,
            "annotations": { "readOnlyHint": self.query, "destructiveHint": !self.query },
            "_meta": meta,
        });
        if let Some(title) = self.title {
            tool["title"] = title.into();
        }
        if let Some(returns) = self.returns.filter(Value::is_object) {
            tool["outputSchema"] = returns;
        }
        serde_json::from_value(tool)
            .map_err(|why| format!("a tool of {} does not read: {why}", served.service))
    }
}

impl Node {
    pub(super) fn new(served: Served) -> Self {
        Self {
            served,
            http: Client::new(),
        }
    }

    async fn idl(&self) -> Result<Idl, String> {
        read(&answered(self.http.get(format!("{}/idl", self.served.url))).await?)
    }

    /// Whether the node runs the image this is of.
    pub(super) async fn is_served(&self) -> bool {
        self.idl()
            .await
            .is_ok_and(|idl| idl.digest == self.served.digest)
    }
}

impl ServerHandler for Node {
    fn get_info(&self) -> ServerConfig {
        ServerConfig::new(
            ServerCapabilities::builder()
                .enable_tools()
                .enable_resources()
                .build(),
        )
    }

    async fn list_tools(
        &self,
        _: Option<PaginatedRequestParams>,
        _: RequestContext<RoleServer>,
    ) -> Result<ListToolsResult, ErrorData> {
        let idl = self.idl().await.map_err(failed)?;
        let tools = idl
            .tools
            .into_iter()
            .filter(|tool| tool.public && !tool.socket)
            .map(|tool| tool.tool(&self.served))
            .collect::<Result<_, _>>()
            .map_err(failed)?;
        Ok(ListToolsResult::with_all_items(tools))
    }

    async fn call_tool(
        &self,
        call: CallToolRequestParams,
        _: RequestContext<RoleServer>,
    ) -> Result<CallToolResponse, ErrorData> {
        let arguments = Value::Object(call.arguments.unwrap_or_default());
        let request = self
            .http
            .post(format!("{}/tools/{}", self.served.url, call.name))
            .header(CALLER, LOCAL)
            .body(arguments.to_string());
        let output = match answered(request).await {
            Ok(body) => read(&body).map_err(failed)?,
            Err(why) => Output::Failed(why),
        };
        Ok(CallToolResponse::Complete(match output {
            Output::Failed(why) => CallToolResult::error(vec![ContentBlock::text(why)]),
            Output::Done(text) => match serde_json::from_str(&text) {
                Ok(result @ Value::Object(_)) => CallToolResult::structured(result),
                _ => CallToolResult::success(vec![ContentBlock::text(text)]),
            },
        }))
    }

    async fn read_resource(
        &self,
        asked: ReadResourceRequestParams,
        _: RequestContext<RoleServer>,
    ) -> Result<ReadResourceResponse, ErrorData> {
        let idl = self.idl().await.map_err(failed)?;
        let view = idl
            .ui
            .into_iter()
            .find(|view| self.served.page(&view.name) == asked.uri)
            .ok_or_else(|| ErrorData::resource_not_found(asked.uri.clone(), None))?;
        let html = answered(
            self.http
                .get(format!("{}/ui/{}", self.served.url, view.name)),
        )
        .await
        .map_err(failed)?;
        let read: ReadResourceResult = serde_json::from_value(json!({ "contents": [{
            "uri": asked.uri,
            "mimeType": PAGE,
            "text": html,
            "_meta": { "ui": { "csp": {
                "connectDomains": view.csp.connect_domains,
                "resourceDomains": view.csp.resource_domains,
                "frameDomains": view.csp.frame_domains,
                "baseUriDomains": view.csp.base_uri_domains,
            } } },
        }] }))
        .map_err(|why| failed(why.to_string()))?;
        Ok(ReadResourceResponse::Complete(read))
    }
}

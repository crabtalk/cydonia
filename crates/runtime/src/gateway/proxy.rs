//! What an agent speaks to at a server's address: the server's tools,
//! resources, prompts and completions as they are, but for the tools it keeps
//! for its own pages.
//!
//! The server's other capabilities are not passed on, nor its notifications
//! but a call's progress.

use crate::{
    gateway::link::{Link, Ui},
    sessions::{Inbound, Input},
};
use artifact::session::chat::AppCall;
use rmcp::{
    ErrorData, RoleServer, ServerHandler,
    model::{
        CallToolRequest, CallToolRequestParams, CallToolResponse, CallToolResult, ClientRequest,
        CompleteRequestParams, CompleteResult, GetPromptRequestParams, GetPromptResponse,
        JsonObject, ListPromptsResult, ListResourceTemplatesResult, ListResourcesResult,
        ListToolsResult, PaginatedRequestParams, ReadResourceRequestParams, ReadResourceResponse,
        RequestMetaObject, ServerCapabilities, ServerConfig,
    },
    service::{PeerRequestOptions, RequestContext, ServiceError},
};
use std::sync::Arc;
use tokio::sync::{Notify, mpsc::UnboundedSender};

/// The `_meta` keys that are about one connection, which each has its own of.
const CONNECTION: &str = "io.modelcontextprotocol/";
const PROGRESS: &str = "progressToken";
/// How much of a call, its arguments and result as JSON, a session keeps for
/// its page.
const SHOWN_BYTES: usize = 1024 * 1024;

#[derive(Clone)]
pub(super) struct Proxy {
    pub link: Arc<Link>,
    /// The session calling, by its record's id, and the runtime holding it.
    pub session: Option<(String, Calls)>,
}

/// Hands the calls that have a page to the runtime.
#[derive(Clone)]
pub(crate) struct Calls {
    pub sender: UnboundedSender<Input>,
    pub wake: Arc<Notify>,
}

impl Proxy {
    /// Hand the call of the tool `name` to the session that made it, where the
    /// tool has a page to show it. A call that failed, or one over
    /// [`SHOWN_BYTES`], is not handed on.
    async fn show(&self, name: &str, input: Option<JsonObject>, result: &CallToolResult) {
        let Some((record, calls)) = &self.session else {
            return;
        };
        if result.is_error == Some(true) {
            return;
        }
        let Ok(Some(tool)) = self.link.tool(name).await else {
            return;
        };
        let Some(page) = Ui::from(&tool).page else {
            return;
        };
        let (Ok(input), Ok(result)) = (
            serde_json::to_string(&input.unwrap_or_default()),
            serde_json::to_string(result),
        ) else {
            return;
        };
        if input.len() + result.len() > SHOWN_BYTES {
            return;
        }
        let call = AppCall {
            server: self.link.server.name.clone(),
            title: tool.title.unwrap_or_else(|| name.to_owned()),
            tool: name.to_owned(),
            page,
            input,
            result,
        };
        let _ = calls.sender.send(Input {
            session: 0,
            generation: 0,
            kind: Inbound::App {
                record: record.clone(),
                call: Box::new(call),
            },
        });
        calls.wake.notify_one();
    }
}

/// What `meta` says that is the server's to read.
pub(super) fn passed(meta: &RequestMetaObject) -> Option<RequestMetaObject> {
    let mut meta = meta.clone();
    meta.0
        .retain(|key, _| !key.starts_with(CONNECTION) && key != PROGRESS);
    (!meta.0.is_empty()).then_some(meta)
}

impl ServerHandler for Proxy {
    fn get_info(&self) -> ServerConfig {
        let Some(info) = self.link.info() else {
            return ServerConfig::default();
        };
        let mut capabilities = ServerCapabilities::default();
        capabilities.tools = info.capabilities.tools.as_ref().map(|_| Default::default());
        capabilities.resources = info
            .capabilities
            .resources
            .as_ref()
            .map(|_| Default::default());
        capabilities.prompts = info
            .capabilities
            .prompts
            .as_ref()
            .map(|_| Default::default());
        capabilities.completions = info.capabilities.completions.clone();
        let mut config = ServerConfig::new(capabilities);
        if let Some(server) = &info.server_info {
            config.server_info = server.clone();
        }
        config.instructions = info.instructions.clone();
        config
    }

    async fn list_tools(
        &self,
        page: Option<PaginatedRequestParams>,
        _: RequestContext<RoleServer>,
    ) -> Result<ListToolsResult, ErrorData> {
        self.link.list(page.map(bare)).await
    }

    async fn call_tool(
        &self,
        mut call: CallToolRequestParams,
        context: RequestContext<RoleServer>,
    ) -> Result<CallToolResponse, ErrorData> {
        if !self.link.offered(&call).await? {
            return Err(ErrorData::invalid_params(
                format!("Unknown tool: {}", call.name),
                None,
            ));
        }
        call.meta = passed(&context.meta);
        let (name, input) = (call.name.clone(), call.arguments.clone());
        let failed = |why: ServiceError| self.link.error(why);
        let mut asked = self
            .link
            .client
            .send_cancellable_request(
                ClientRequest::CallToolRequest(CallToolRequest::new(call)),
                PeerRequestOptions::no_options(),
            )
            .await
            .map_err(failed)?;
        let progress = asked.progress_token.clone();
        if let Some(token) = context.meta.get_progress_token() {
            self.link
                .follow(progress.clone(), context.peer.clone(), token);
        }
        let answer = tokio::select! {
            answer = &mut asked.rx => Some(answer),
            () = context.ct.cancelled() => None,
        };
        self.link.unfollow(&progress);
        let Some(answer) = answer else {
            let _ = asked.cancel(Some("the agent cancelled it".into())).await;
            return Err(ErrorData::internal_error("cancelled", None));
        };
        let answer = answer
            .unwrap_or(Err(ServiceError::TransportClosed))
            .map_err(failed)?;
        let answer = self.link.answered(answer)?;
        if let CallToolResponse::Complete(result) = &answer {
            self.show(&name, input, result).await;
        }
        Ok(answer)
    }

    async fn list_resources(
        &self,
        page: Option<PaginatedRequestParams>,
        _: RequestContext<RoleServer>,
    ) -> Result<ListResourcesResult, ErrorData> {
        self.link
            .client
            .list_resources(page.map(bare))
            .await
            .map_err(|why| self.link.error(why))
    }

    async fn list_resource_templates(
        &self,
        page: Option<PaginatedRequestParams>,
        _: RequestContext<RoleServer>,
    ) -> Result<ListResourceTemplatesResult, ErrorData> {
        self.link
            .client
            .list_resource_templates(page.map(bare))
            .await
            .map_err(|why| self.link.error(why))
    }

    async fn read_resource(
        &self,
        mut read: ReadResourceRequestParams,
        context: RequestContext<RoleServer>,
    ) -> Result<ReadResourceResponse, ErrorData> {
        read.meta = passed(&context.meta);
        self.link
            .client
            .read_resource_once(read)
            .await
            .map_err(|why| self.link.error(why))
    }

    async fn list_prompts(
        &self,
        page: Option<PaginatedRequestParams>,
        _: RequestContext<RoleServer>,
    ) -> Result<ListPromptsResult, ErrorData> {
        self.link
            .client
            .list_prompts(page.map(bare))
            .await
            .map_err(|why| self.link.error(why))
    }

    async fn get_prompt(
        &self,
        mut prompt: GetPromptRequestParams,
        context: RequestContext<RoleServer>,
    ) -> Result<GetPromptResponse, ErrorData> {
        prompt.meta = passed(&context.meta);
        self.link
            .client
            .get_prompt_once(prompt)
            .await
            .map_err(|why| self.link.error(why))
    }

    async fn complete(
        &self,
        mut asked: CompleteRequestParams,
        context: RequestContext<RoleServer>,
    ) -> Result<CompleteResult, ErrorData> {
        asked.meta = passed(&context.meta);
        self.link
            .client
            .complete(asked)
            .await
            .map_err(|why| self.link.error(why))
    }
}

/// `page` without the `_meta` it came with.
pub(super) fn bare(mut page: PaginatedRequestParams) -> PaginatedRequestParams {
    page.meta = None;
    page
}

//! What an agent speaks to at a server's address: the server's tools,
//! resources, prompts and completions as they are, but for the tools it keeps
//! for its own pages.
//!
//! The server's other capabilities are not passed on, nor its notifications
//! but a call's progress.

use crate::gateway::link::Link;
use rmcp::{
    ErrorData, RoleServer, ServerHandler,
    model::{
        CallToolRequest, CallToolRequestParams, CallToolResponse, CallToolResult, ClientRequest,
        CompleteRequestParams, CompleteResult, GetPromptRequestParams, GetPromptResponse,
        ListPromptsResult, ListResourceTemplatesResult, ListResourcesResult, ListToolsResult,
        PaginatedRequestParams, ReadResourceRequestParams, ReadResourceResponse, RequestMetaObject,
        ServerCapabilities, ServerConfig, ServerResult,
    },
    service::{PeerRequestOptions, RequestContext, ServiceError},
};
use serde_json::json;
use std::sync::Arc;

/// The `_meta` keys that are about one connection, which each has its own of.
const CONNECTION: &str = "io.modelcontextprotocol/";
const PROGRESS: &str = "progressToken";

#[derive(Clone)]
pub(super) struct Proxy {
    pub link: Arc<Link>,
}

/// What `meta` says that is the server's to read.
fn passed(meta: &RequestMetaObject) -> Option<RequestMetaObject> {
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
        match answer {
            ServerResult::CallToolResult(result) => Ok(CallToolResponse::Complete(result)),
            ServerResult::InputRequiredResult(result) => {
                Ok(CallToolResponse::InputRequired(result))
            }
            // A result without the `content` it should have.
            ServerResult::CustomResult(mut result) => {
                if let Some(result) = result.0.as_object_mut() {
                    result.entry("content").or_insert_with(|| json!([]));
                }
                serde_json::from_value::<CallToolResult>(result.0)
                    .map(CallToolResponse::Complete)
                    .map_err(|why| ErrorData::internal_error(why.to_string(), None))
            }
            _ => Err(failed(ServiceError::UnexpectedResponse)),
        }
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
fn bare(mut page: PaginatedRequestParams) -> PaginatedRequestParams {
    page.meta = None;
    page
}

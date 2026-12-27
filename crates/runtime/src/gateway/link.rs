//! One connection to one of the user's servers, with Cydonia as its client.

use crate::{
    agent::{mcp::McpServer, path},
    gateway::{Gateway, vault::Vault},
};
use artifact::{
    session::chat::{AppCall, AppData},
    stamp,
};
use axum::http::header;
use protocol::app::Unopened;
use rmcp::{
    ClientHandler, RoleClient, RoleServer,
    model::{
        CallToolRequestParams, CallToolResponse, CallToolResult, ClientCapabilities, ClientConfig,
        ErrorData, Implementation, JsonObject, PaginatedRequestParams, ProgressNotificationParam,
        ProgressToken, ProtocolVersion, ServerPeerInfo, ServerResult, SubscriptionFilter, Tool,
    },
    service::{
        ClientInitializeError, ClientLifecycleMode, ClientServiceExt as _, NotificationContext,
        Peer, RunningService, ServiceError, Subscription,
    },
    transport::{
        StreamableHttpClientTransport, TokioChildProcess,
        auth::{AuthClient, AuthorizationManager},
        streamable_http_client::{
            AuthRequiredError, StreamableHttpClientTransportConfig, StreamableHttpError,
        },
    },
};
use serde_json::{Value, json};
use std::{
    collections::HashMap,
    fmt,
    path::{Path, PathBuf},
    process::Stdio,
    sync::{
        Arc, Mutex, PoisonError, Weak,
        atomic::{AtomicBool, Ordering},
    },
    time::Duration,
};
use tokio::{
    io::{AsyncBufReadExt as _, BufReader},
    process::{ChildStderr, Command},
    sync::Notify,
};

/// The MCP Apps extension.
pub const UI: &str = "io.modelcontextprotocol/ui";
/// The page an MCP App is.
pub const PAGE: &str = "text/html;profile=mcp-app";
/// What a page's address starts with.
const PAGES: &str = "ui://";
/// Where a tool's `_meta` names its page in servers written before the
/// extension was settled.
const FLAT_PAGE: &str = "ui/resourceUri";

/// How much of a call, its arguments and result as JSON, is kept for its page.
const SHOWN_BYTES: usize = 1024 * 1024;

/// How long a server is given to answer that it is there. A command may be
/// installing itself first, as `npx` does.
const OPENING: Duration = Duration::from_secs(90);
/// How much of what a command wrote to its stderr is kept, for saying why it
/// did not start.
const STDERR_LINES: usize = 6;
/// How long before a server is asked again for the notices it stopped sending.
const RELISTEN: Duration = Duration::from_secs(30);

/// `CREATE_NO_WINDOW` from the Win32 process creation flags.
#[cfg(windows)]
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

/// The agents waiting for a call's progress: each with the token it asked
/// with, by the token the server was asked with.
type Progress = Arc<Mutex<HashMap<ProgressToken, (Peer<RoleServer>, ProgressToken)>>>;

/// Why a server could not be reached.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Refused {
    /// It takes a sign-in, and there is none it accepts.
    SignIn(String),
    Failed(String),
}

impl fmt::Display for Refused {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::SignIn(name) => write!(
                f,
                "{name} needs the user to sign in: Settings › MCP in Cydonia, then Sign in"
            ),
            Self::Failed(why) => f.write_str(why),
        }
    }
}

impl From<Refused> for Unopened {
    fn from(refused: Refused) -> Self {
        match refused {
            Refused::SignIn(_) => Self::SignIn,
            Refused::Failed(why) => Self::Unreached(why),
        }
    }
}

/// How a server stands.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Status {
    Connected { tools: usize, signed_in: bool },
    SignIn,
    Failed(String),
}

impl From<Refused> for Status {
    fn from(refused: Refused) -> Self {
        match refused {
            Refused::SignIn(_) => Self::SignIn,
            Refused::Failed(why) => Self::Failed(why),
        }
    }
}

/// What a tool says of the server's pages.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Ui {
    /// The `ui://` page that shows a call of it.
    pub page: Option<String>,
    /// Whether it is offered to agents.
    pub model: bool,
    /// Whether the server's own pages may call it.
    pub app: bool,
    /// Whether the user may open its page with no call of an agent's before
    /// it.
    pub global: bool,
}

impl From<&Tool> for Ui {
    fn from(tool: &Tool) -> Self {
        let meta = tool.meta.as_ref();
        let ui = meta.and_then(|meta| meta.get("ui"));
        let listed = ui
            .and_then(|ui| ui.get("visibility"))
            .and_then(Value::as_array);
        let says = |who: &str| listed.is_none_or(|listed| listed.iter().any(|held| held == who));
        let page = ui
            .and_then(|ui| ui.get("resourceUri"))
            .or_else(|| meta.and_then(|meta| meta.get(FLAT_PAGE)))
            .and_then(Value::as_str)
            .filter(|page| page.starts_with(PAGES))
            .map(str::to_owned);
        let marked = ui
            .and_then(|ui| ui.get("entrypoints"))
            .and_then(Value::as_array)
            .is_some_and(|listed| listed.iter().any(|entry| entry["type"] == "global"));
        // It is opened with no arguments.
        let bare = tool
            .input_schema
            .get("required")
            .and_then(Value::as_array)
            .is_none_or(Vec::is_empty);
        Self {
            global: marked && bare && page.is_some(),
            page,
            model: says("model"),
            app: says("app"),
        }
    }
}

/// What a person is told `tool` is called.
pub(super) fn title(tool: &Tool) -> String {
    let annotated = tool
        .annotations
        .as_ref()
        .and_then(|held| held.title.clone());
    tool.title
        .clone()
        .or(annotated)
        .unwrap_or_else(|| tool.name.to_string())
}

pub struct Link {
    pub server: McpServer,
    /// Where a server that is a command runs, but for the home directory.
    pub(super) project: Option<PathBuf>,
    /// Whether the connection carries a sign-in.
    pub signed_in: bool,
    pub(super) client: RunningService<RoleClient, Client>,
    /// The tools as last listed, by name.
    tools: Mutex<HashMap<String, Tool>>,
    /// Set once the server refuses the sign-in it was opened with.
    pub(super) refused: AtomicBool,
}

impl Link {
    pub(super) async fn open(server: McpServer, project: Option<PathBuf>) -> Result<Self, Refused> {
        let opened = tokio::time::timeout(OPENING, async {
            match (&server.command, &server.url) {
                (Some(command), _) => Client::run(command, &server, project.as_deref())
                    .await
                    .map(|client| (client, false)),
                (None, Some(url)) => Client::dial(url, &server).await,
                (None, None) => Err(Refused::Failed("it has no command and no address".into())),
            }
        })
        .await;
        let (client, signed_in) = opened.unwrap_or_else(|_| {
            Err(Refused::Failed(format!(
                "no answer in {} seconds",
                OPENING.as_secs()
            )))
        })?;
        Ok(Self {
            server,
            project,
            signed_in,
            client,
            tools: Mutex::default(),
            refused: AtomicBool::new(false),
        })
    }

    /// List the tools again each time the server says they or its pages
    /// changed, for as long as `link` is held.
    pub(super) fn keep_listed(link: &Arc<Self>) {
        let changes = link.client.service().changes.clone();
        let link = Arc::downgrade(link);
        tokio::spawn(async move {
            let mut listening = Self::listen(&link).await;
            loop {
                let changed = tokio::select! {
                    () = changes.notified() => true,
                    said = Self::heard(&mut listening) => said,
                };
                if !changed {
                    tokio::time::sleep(RELISTEN).await;
                    listening = Self::listen(&link).await;
                }
                let Some(link) = link.upgrade().filter(|link| !link.is_closed()) else {
                    return;
                };
                // With no subscription there may have been a change unheard.
                let _ = link.tools().await;
                if changed {
                    Gateway::get().changed(&link.server.name);
                }
            }
        });
    }

    /// Ask the server for its notices of changes, where it sends them to a
    /// subscription alone, as it does from MCP 2026-07-28 on.
    async fn listen(link: &Weak<Self>) -> Option<Subscription> {
        let peer = {
            let link = link.upgrade()?;
            let info = link.info()?;
            let subscribes = info.protocol_version >= ProtocolVersion::V_2026_07_28;
            subscribes.then(|| (link.client.peer().clone(), info))
        };
        let (peer, info) = peer?;
        let tools = info.capabilities.tools.as_ref();
        let resources = info.capabilities.resources.as_ref();
        let mut asked = SubscriptionFilter::new();
        asked.tools_list_changed = tools
            .and_then(|held| held.list_changed)
            .filter(|says| *says);
        asked.resources_list_changed = resources
            .and_then(|held| held.list_changed)
            .filter(|says| *says);
        if asked == SubscriptionFilter::new() {
            return None;
        }
        peer.listen(asked).await.ok()
    }

    /// Whether `listening` brought a notice, rather than ended. Never answers
    /// without one.
    async fn heard(listening: &mut Option<Subscription>) -> bool {
        match listening {
            Some(listening) => matches!(listening.next().await, Ok(Some(_))),
            None => std::future::pending().await,
        }
    }

    pub fn is_closed(&self) -> bool {
        self.refused.load(Ordering::Relaxed)
            || self.client.is_closed()
            || self.client.is_transport_closed()
    }

    pub(super) fn info(&self) -> Option<Arc<ServerPeerInfo>> {
        self.client.peer_info()
    }

    /// Every tool the server has, those for its own pages among them.
    pub async fn tools(&self) -> Result<Vec<Tool>, Refused> {
        let has = self
            .info()
            .is_some_and(|info| info.capabilities.tools.is_some());
        if !has {
            return Ok(Vec::new());
        }
        let tools = self
            .client
            .list_all_tools()
            .await
            .map_err(|why| self.refusal(why))?;
        let mut held = self.tools.lock().unwrap_or_else(PoisonError::into_inner);
        *held = tools
            .iter()
            .map(|tool| (tool.name.to_string(), tool.clone()))
            .collect();
        drop(held);
        Gateway::get().note(self, &tools);
        Ok(tools)
    }

    /// The tool named `name`, listing them where it has not been seen.
    pub async fn tool(&self, name: &str) -> Result<Option<Tool>, Refused> {
        let held = || {
            self.tools
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .get(name)
                .cloned()
        };
        if let Some(tool) = held() {
            return Ok(Some(tool));
        }
        self.tools().await?;
        Ok(held())
    }

    /// One page of the tools an agent is offered.
    pub(super) async fn list(
        &self,
        page: Option<PaginatedRequestParams>,
    ) -> Result<rmcp::model::ListToolsResult, ErrorData> {
        let first = page.as_ref().is_none_or(|page| page.cursor.is_none());
        let mut listed = self
            .client
            .list_tools(page)
            .await
            .map_err(|why| self.error(why))?;
        if first && listed.next_cursor.is_none() {
            Gateway::get().note(self, &listed.tools);
        }
        self.tools
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .extend(
                listed
                    .tools
                    .iter()
                    .map(|tool| (tool.name.to_string(), tool.clone())),
            );
        listed.tools.retain(|tool| Ui::from(tool).model);
        Ok(listed)
    }

    /// Whether an agent may make this call. A tool the server does not list is
    /// left to the server to refuse.
    pub(super) async fn offered(&self, call: &CallToolRequestParams) -> Result<bool, ErrorData> {
        let tool = self
            .tool(&call.name)
            .await
            .map_err(|refused| ErrorData::internal_error(refused.to_string(), None))?;
        Ok(tool.is_none_or(|tool| Ui::from(&tool).model))
    }

    /// Send the progress of the call asked with `asked` on to `agent`, which
    /// knows it by `token`.
    pub(super) fn follow(
        &self,
        asked: ProgressToken,
        agent: Peer<RoleServer>,
        token: ProgressToken,
    ) {
        self.client
            .service()
            .progress
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .insert(asked, (agent, token));
    }

    pub(super) fn unfollow(&self, asked: &ProgressToken) {
        self.client
            .service()
            .progress
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .remove(asked);
    }

    /// `why` as an agent is told it: the server's own errors as they came.
    pub(super) fn error(&self, why: ServiceError) -> ErrorData {
        match why {
            ServiceError::McpError(error) => error,
            why => ErrorData::internal_error(self.refusal(why).to_string(), None),
        }
    }

    /// The call of `tool` as its page shows it. `None` for a tool without a
    /// page, a call that failed and one over [`SHOWN_BYTES`].
    pub(super) fn shown(
        &self,
        tool: &Tool,
        input: Option<JsonObject>,
        result: &CallToolResult,
    ) -> Option<AppCall> {
        if result.is_error == Some(true) {
            return None;
        }
        let page = Ui::from(tool).page?;
        let input = serde_json::to_string(&input.unwrap_or_default()).ok()?;
        let result = serde_json::to_string(result).ok()?;
        (input.len() + result.len() <= SHOWN_BYTES).then(|| AppCall {
            id: stamp::fresh().to_string(),
            server: self.server.name.clone(),
            tool: tool.name.to_string(),
            title: title(tool),
            page,
            data: Some(AppData { input, result }),
        })
    }

    /// What the server answered a tool's call with.
    pub(super) fn answered(&self, answer: ServerResult) -> Result<CallToolResponse, ErrorData> {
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
            _ => Err(self.error(ServiceError::UnexpectedResponse)),
        }
    }

    fn refusal(&self, why: ServiceError) -> Refused {
        if wants_sign_in(&why) {
            self.refused.store(true, Ordering::Relaxed);
            return Refused::SignIn(self.server.name.clone());
        }
        Refused::Failed(why.to_string())
    }
}

impl Drop for Link {
    /// Ends [`Self::keep_listed`].
    fn drop(&mut self) {
        self.client.service().changes.notify_one();
    }
}

/// Whether a sign-in is what `why` comes down to.
fn wants_sign_in(why: &(dyn std::error::Error + 'static)) -> bool {
    use rmcp::transport::auth::AuthError;
    let mut why = Some(why);
    while let Some(at) = why {
        if at.is::<AuthRequiredError>()
            || matches!(
                at.downcast_ref(),
                Some(
                    AuthError::AuthorizationRequired
                        | AuthError::TokenRefreshRejected { .. }
                        | AuthError::TokenExpired
                )
            )
        {
            return true;
        }
        why = at.source();
    }
    false
}

/// `why` as a person is told it, of the server at `host`.
fn said(why: &ClientInitializeError, host: &str) -> String {
    match why {
        ClientInitializeError::LegacyFallbackFailed { fallback, .. } => said(fallback, host),
        ClientInitializeError::TransportError { error, .. } => {
            match error
                .error
                .downcast_ref::<StreamableHttpError<reqwest::Error>>()
            {
                Some(StreamableHttpError::Client(why)) if why.is_connect() => {
                    format!("nothing answers at {host}")
                }
                // The status, then what the server said with it.
                Some(StreamableHttpError::UnexpectedServerResponse(answer)) => {
                    let answer = answer.trim_start_matches("HTTP ");
                    let status = answer.split(':').next().unwrap_or(answer);
                    format!("{host} answered {status}")
                }
                Some(StreamableHttpError::SessionExpired) => {
                    format!("{host} answered 404 Not Found")
                }
                Some(StreamableHttpError::UnexpectedContentType(_)) => {
                    format!("what answers at {host} is not an MCP server")
                }
                _ => error.error.to_string(),
            }
        }
        why => why.to_string(),
    }
}

/// Cydonia as the server's client.
#[derive(Clone, Default)]
pub(super) struct Client {
    progress: Progress,
    /// Notified when the server says its tools or pages changed.
    changes: Arc<Notify>,
}

impl Client {
    async fn serve<T, E, A>(
        transport: T,
    ) -> Result<RunningService<RoleClient, Self>, Box<ClientInitializeError>>
    where
        T: rmcp::transport::IntoTransport<RoleClient, E, A>,
        E: std::error::Error + Send + Sync + 'static,
    {
        Self::default()
            .serve_with_lifecycle(
                transport,
                ClientLifecycleMode::Auto {
                    preferred_versions: vec![ProtocolVersion::V_2026_07_28],
                    legacy_version: None,
                },
            )
            .await
            .map_err(Box::new)
    }

    /// Start `server`'s command and speak to it over its stdio.
    async fn run(
        program: &str,
        server: &McpServer,
        project: Option<&Path>,
    ) -> Result<RunningService<RoleClient, Self>, Refused> {
        let failed = |why: String| Refused::Failed(why);
        let mut command = Command::new(path::program(program));
        command.args(&server.args).envs(&server.env);
        if let Some(dir) = project.map(Path::to_owned).or_else(dirs::home_dir) {
            command.current_dir(dir);
        }
        #[cfg(windows)]
        command.creation_flags(CREATE_NO_WINDOW);
        let (child, stderr) = TokioChildProcess::builder(command)
            .stderr(Stdio::piped())
            .spawn()
            .map_err(|why| failed(format!("{program}: {why}")))?;
        let said = Arc::new(Mutex::new(Vec::new()));
        if let Some(stderr) = stderr {
            tokio::spawn(tail(stderr, said.clone()));
        }
        Self::serve(child).await.map_err(|why| {
            let said = said.lock().unwrap_or_else(PoisonError::into_inner);
            failed(match said.is_empty() {
                true => why.to_string(),
                false => said.join("\n"),
            })
        })
    }

    /// Connect to `server` at `url`, with its headers, and the sign-in kept for
    /// it where there is one. Whether one was used comes with the connection.
    async fn dial(
        url: &str,
        server: &McpServer,
    ) -> Result<(RunningService<RoleClient, Self>, bool), Refused> {
        let refused = |why: Box<ClientInitializeError>| {
            let sign_in = why.is_authorization_required() || wants_sign_in(&*why);
            match sign_in {
                true if server.is_keyed() => Refused::Failed(format!(
                    "{} did not accept the {} header",
                    server.host(),
                    header::AUTHORIZATION
                )),
                true => Refused::SignIn(server.name.clone()),
                false => Refused::Failed(said(&why, &server.host())),
            }
        };
        let failed = |why: &dyn fmt::Display| Refused::Failed(why.to_string());
        let vault = Vault {
            server: url.to_owned(),
        };
        let mut config = StreamableHttpClientTransportConfig::with_uri(url);
        config.custom_headers = server.carried().map_err(|why| failed(&why))?;
        // Following a redirect would hand the token or the headers to where it
        // leads.
        let direct = || {
            reqwest::Client::builder()
                .redirect(reqwest::redirect::Policy::none())
                .build()
        };
        if !server.is_keyed()
            && server.is_private()
            && vault.held().map_err(|why| failed(&why))?.is_some()
        {
            let mut manager = AuthorizationManager::new(url)
                .await
                .map_err(|why| failed(&why))?;
            manager.set_credential_store(vault);
            if manager
                .initialize_from_store()
                .await
                .map_err(|why| failed(&why))?
            {
                let http = direct().map_err(|why| failed(&why))?;
                let transport = StreamableHttpClientTransport::with_client(
                    AuthClient::new(http, manager),
                    config,
                );
                return Self::serve(transport)
                    .await
                    .map(|client| (client, true))
                    .map_err(refused);
            }
        }
        let transport = match server.headers.is_empty() {
            true => StreamableHttpClientTransport::from_config(config),
            false => StreamableHttpClientTransport::with_client(
                direct().map_err(|why| failed(&why))?,
                config,
            ),
        };
        Self::serve(transport)
            .await
            .map(|client| (client, false))
            .map_err(refused)
    }
}

/// Keep the last lines of `stderr` in `said`.
async fn tail(stderr: ChildStderr, said: Arc<Mutex<Vec<String>>>) {
    let mut lines = BufReader::new(stderr).lines();
    while let Ok(Some(line)) = lines.next_line().await {
        let mut said = said.lock().unwrap_or_else(PoisonError::into_inner);
        if said.len() == STDERR_LINES {
            said.remove(0);
        }
        said.push(line);
    }
}

impl ClientHandler for Client {
    fn get_info(&self) -> ClientConfig {
        let mut ui = JsonObject::new();
        ui.insert("mimeTypes".to_owned(), json!([PAGE]));
        let mut capabilities = ClientCapabilities::default();
        capabilities.extensions = Some([(UI.to_owned(), ui)].into_iter().collect());
        ClientConfig::new(
            capabilities,
            Implementation::new("cydonia", env!("CARGO_PKG_VERSION")),
        )
    }

    async fn on_tool_list_changed(&self, _: NotificationContext<RoleClient>) {
        self.changes.notify_one();
    }

    async fn on_resource_list_changed(&self, _: NotificationContext<RoleClient>) {
        self.changes.notify_one();
    }

    async fn on_progress(
        &self,
        mut progress: ProgressNotificationParam,
        _: NotificationContext<RoleClient>,
    ) {
        let follower = self
            .progress
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .get(&progress.progress_token)
            .cloned();
        if let Some((agent, token)) = follower {
            progress.progress_token = token;
            let _ = agent.notify_progress(progress).await;
        }
    }
}

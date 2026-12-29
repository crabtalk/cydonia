//! One ACP session over a spawned agent subprocess.
//!
//! ACP connections run on Tokio; GPUI uses a separate executor.

use crate::{
    agent::{context, mcp, path, serve},
    attachment,
    gateway::Gateway,
    windows::Answer,
};
use ::mcp::Server;
use anyhow::{Result, anyhow};
use artifact::session::number::Number;
use cydonia_acp::{
    AgentConn, Direction, Error, Tap,
    client::{HistoryEntry, HistoryFork, HistoryRole},
    proto::{
        AuthenticateRequest, CancelNotification, ClientCapabilities, ContentBlock, EnvVariable,
        FileSystemCapabilities, HttpHeader, ImageContent, InitializeRequest, InitializeResponse,
        LoadSessionRequest, McpServer, McpServerHttp, McpServerStdio, NewSessionRequest,
        NewSessionResponse, PromptRequest, ReadTextFileRequest, ReadTextFileResponse,
        RequestPermissionRequest, RequestPermissionResponse, SessionConfigOptionValue, SessionId,
        SessionUpdate, SetSessionConfigOptionRequest, SetSessionModeRequest, StopReason,
        WriteTextFileResponse,
    },
};
use cydonia_acp_events::{self as acp_events, Reply};
use protocol::{
    agent::Agent,
    choices::{self, Choices},
    focus,
};
use std::{
    path::PathBuf,
    process::Stdio,
    sync::{Arc, OnceLock},
    time::Duration,
};
use tokio::{
    io::{AsyncBufReadExt, BufReader},
    process::{Child, ChildStderr, Command},
    runtime::Runtime,
    sync::{Mutex, mpsc, oneshot},
};

/// `CREATE_NO_WINDOW` from the Win32 process creation flags.
#[cfg(windows)]
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

/// Where the protocol tap writes, and the switch that echoes an agent's stderr
/// to ours on the way past — it reaches the transcript either way.
const DEBUG: &str = "CYDONIA_DEBUG";

/// How long a `session/cancel` already on the wire is given to land before the
/// process is killed under it.
///
/// Short, because it is all this can buy. Closing the agent's stdin — the thing
/// that would actually let it wind itself up — is not reachable from here:
/// cydonia-acp's read loop holds a `Peer` of its own, so the write loop that owns
/// stdin outlives every handle this side can drop.
const SHUTDOWN_GRACE: Duration = Duration::from_millis(250);
/// How long a window is given to say which app pages the user has open.
const PAGES: Duration = Duration::from_secs(2);

// A GPUI (or any multi-threaded) frontend holds `Session` in its UI state
// and moves `Event` — reply included — across executor threads.
const _: () = {
    const fn assert_send<T: Send>() {}
    assert_send::<Session>();
    assert_send::<Event>();
};

/// The runtime every connection runs on, started on first use.
pub fn runtime() -> &'static Runtime {
    static RUNTIME: OnceLock<Runtime> = OnceLock::new();
    RUNTIME.get_or_init(|| Runtime::new().expect("failed to start the tokio runtime"))
}

/// Protocol updates and process events for the frontend.
pub enum Event {
    Update(SessionUpdate),
    /// The agent asks the user to authorize a tool call.
    Permission(RequestPermissionRequest, Reply<RequestPermissionResponse>),
    /// One line the agent wrote to its stderr. Not protocol — the runtime
    /// under it talking, or the shell that could not start it — so it arrives
    /// off its own task and only approximately in step with the rest.
    Stderr(String),
    /// The prompt turn settled: its stop reason, or the agent's error.
    TurnDone(Result<StopReason, Error>),
    /// The agent's read loop ended — the process died or closed its stdout.
    /// Last in wire order, so any final updates land before the frontend
    /// gives the session up.
    Closed,
}

/// The frontend's receiving end.
pub type Events = mpsc::UnboundedReceiver<Event>;

/// The agent side's sending end.
pub type Sender = mpsc::UnboundedSender<Event>;

/// Open the channel a session runs on.
///
/// The caller holds both halves and lends the sender to [`Session::spawn`],
/// rather than being given the pair back by it. A launch that fails is why:
/// the process can write to its stderr and die without ever answering
/// `initialize`, and a receiver created inside the launch would be dropped
/// with the error, taking the only account of what went wrong with it.
pub fn channel() -> (Sender, Events) {
    mpsc::unbounded_channel()
}

/// A live session: the connection, its identity, and the agent process.
pub struct Session {
    /// `Some` for the whole of a session's life — emptied only by
    /// [`Session::drop`], which has to take it to close it before the process.
    conn: Option<AgentConn>,
    tx: mpsc::UnboundedSender<Event>,
    bridge: Bridge,
    /// The agent process. Held in an `Option` for the same reason as `conn`.
    child: Option<Child>,
    pub session_id: SessionId,
    pub init: InitializeResponse,
    pub response: NewSessionResponse,
    pub cwd: PathBuf,
    /// True when an existing session was loaded (history replayed as
    /// queued [`Event::Update`]s) instead of a fresh one created.
    pub loaded: bool,
    /// The [`Gateway::offered`] it was given its servers under.
    pub offered: u64,
    built_in_mcp: bool,
    history_fork: Option<Arc<Mutex<HistoryFork>>>,
}

/// How to open a session.
#[derive(Default)]
pub struct Launch {
    /// The session's working directory.
    pub cwd: PathBuf,
    /// A session to load instead of starting fresh.
    pub previous: Option<String>,
    /// Whether a `previous` that does not load fails the launch, rather than
    /// starting fresh.
    pub strict: bool,
    pub history: Option<Vec<HistoryEntry>>,
    pub history_pending: bool,
    pub choices: Choices,
    /// The id the session is filed under, which our MCP server is told so its
    /// tools know which session is calling.
    pub record: Option<String>,
}

impl Launch {
    pub fn new(cwd: PathBuf) -> Self {
        Self {
            cwd,
            ..Default::default()
        }
    }
}

impl Session {
    /// Spawn `entry` over stdio, initialize, and open a session. The agent
    /// dies with the returned [`Session`].
    ///
    /// With [`Launch::previous`] set and the agent capable, `session/load`
    /// replays that session's history instead of starting fresh; a failed
    /// load (stale id, agent restart) falls back to a new session unless
    /// [`Launch::strict`].
    pub async fn spawn(entry: &Agent, launch: Launch, tx: Sender) -> Result<Self> {
        let mut command = Command::new(path::program(&entry.command));
        command.args(&entry.args).envs(&entry.env);
        // A console program started from a GUI process opens a console window
        // of its own on Windows.
        #[cfg(windows)]
        command.creation_flags(CREATE_NO_WINDOW);
        // HTTP clients can inherit a system proxy that does not exempt IP
        // loopback addresses. Our MCP server must be reached directly. Merge
        // both spellings because agents differ in which one they honor.
        command.envs(mcp::bypass_environment(&entry.env));
        // An agent's diagnostics are not this app's to print. cydonia-acp leaves the
        // choice to the caller — "a TUI usually wants it captured and a CLI
        // usually does not" — and a desktop app that inherits them sprays a
        // node SDK's teardown chatter over whichever terminal happened to
        // launch it, about a shutdown the user asked for.
        //
        // Captured rather than discarded, though, because it is the only
        // account of a process that dies without ever speaking protocol: the
        // `#!/usr/bin/env node` shim that found no node, the package that
        // would not resolve. It reaches the transcript as the execution it is
        // — see [`Event::Stderr`]. `CYDONIA_DEBUG`, which already redirects
        // the protocol tap, still echoes the lines where a developer looks.
        command.stderr(Stdio::piped());

        Gateway::get().reload();
        let offered = Gateway::get().offered();
        let configured = Gateway::get().servers();

        let (client, events) = acp_events::channel();
        let (conn, mut child) = cydonia_acp::spawn(&mut command, client, debug_tap())
            .map_err(|e| anyhow!("failed to start {}: {}", entry.command, error_text(&e)))?;
        if let Some(stderr) = child.stderr.take() {
            runtime().spawn(drain(stderr, tx.clone()));
        }

        let bridge = Bridge::spawn(events, tx.clone());
        let mut session = Self::open(conn, child, tx, bridge, launch, configured).await?;
        session.offered = offered;
        Ok(session)
    }

    async fn open(
        conn: AgentConn,
        child: Child,
        tx: mpsc::UnboundedSender<Event>,
        bridge: Bridge,
        launch: Launch,
        configured: Vec<mcp::McpServer>,
    ) -> Result<Self> {
        let cwd = launch.cwd.clone();
        let init = conn
            .initialize(InitializeRequest::new(ClientCapabilities {
                fs: FileSystemCapabilities {
                    read_text_file: true,
                    write_text_file: true,
                    meta: None,
                },
                ..Default::default()
            }))
            .await
            .map_err(|e| anyhow!("initialize failed: {}", error_text(&e)))?;

        // Only now are the agent's MCP capabilities known, so remote
        // servers can be dropped for agents that can't reach them.
        let (mcp_servers, built_in_mcp) =
            acp_mcp_servers(&configured, &init, &cwd, launch.record.as_deref()).await;

        let mut loaded = false;
        let mut response = None;
        if let Some(id) = launch
            .previous
            .clone()
            .filter(|_| init.agent_capabilities.load_session)
        {
            let load = || LoadSessionRequest {
                mcp_servers: mcp_servers.clone(),
                ..LoadSessionRequest::new(id.clone(), cwd.clone())
            };
            let result = match conn.load_session(load()).await {
                Err(e) if e.is_auth_required() => {
                    authenticate(&conn, &init).await?;
                    conn.load_session(load()).await
                }
                other => other,
            };
            match result {
                Ok(load_response) => {
                    response = Some(NewSessionResponse {
                        session_id: id.clone().into(),
                        modes: load_response.modes,
                        config_options: load_response.config_options,
                        meta: None,
                    });
                    loaded = true;
                }
                Err(e) if launch.strict => {
                    return Err(anyhow!("session/load failed: {}", error_text(&e)));
                }
                // Stale id, or the agent's state gone.
                Err(_) => {}
            }
        }

        let response = match response {
            Some(response) => response,
            None => {
                let new_session = || NewSessionRequest {
                    mcp_servers: mcp_servers.clone(),
                    ..NewSessionRequest::new(cwd.clone())
                };
                match conn.new_session(new_session()).await {
                    Ok(response) => response,
                    Err(e) if e.is_auth_required() => {
                        authenticate(&conn, &init).await?;
                        conn.new_session(new_session()).await.map_err(|e| {
                            anyhow!(
                                "session/new failed after authentication: {}",
                                error_text(&e)
                            )
                        })?
                    }
                    Err(e) => return Err(anyhow!("session/new failed: {}", error_text(&e))),
                }
            }
        };

        let history_fork = if !loaded || launch.history_pending {
            if let Some(mut history) = launch.history {
                if init.agent_capabilities.prompt_capabilities.image {
                    history = tokio::task::spawn_blocking(move || {
                        for entry in &mut history {
                            if entry.role == HistoryRole::User {
                                let paths: Vec<_> = entry
                                    .content
                                    .iter()
                                    .flat_map(|block| match block {
                                        ContentBlock::Text(text) => {
                                            attachment::attached(&text.text)
                                        }
                                        _ => Vec::new(),
                                    })
                                    .collect();
                                entry.content.extend(
                                    paths
                                        .iter()
                                        .filter_map(|path| attachment::encode(path))
                                        .map(|(data, mime)| {
                                            ContentBlock::Image(ImageContent {
                                                data,
                                                mime_type: mime.to_owned(),
                                                uri: None,
                                                annotations: None,
                                                meta: None,
                                            })
                                        }),
                                );
                            }
                        }
                        history
                    })
                    .await
                    .map_err(|e| anyhow!("fork history preparation failed: {e}"))?;
                }
                Some(Arc::new(Mutex::new(HistoryFork::restore(
                    conn.clone(),
                    response.clone(),
                    history,
                ))))
            } else {
                None
            }
        } else {
            None
        };

        let mut session = Self {
            conn: Some(conn),
            tx,
            bridge,
            child: Some(child),
            session_id: response.session_id.clone(),
            init,
            response,
            cwd,
            loaded,
            offered: 0,
            built_in_mcp,
            history_fork,
        };
        session.restore_choices(&launch.choices).await?;
        session.bridge.flush().await;
        Ok(session)
    }

    /// Restore supported choices before the first queued prompt can run.
    async fn restore_choices(&mut self, choices: &Choices) -> Result<()> {
        if let Some(mode) = &choices.mode
            && let Some(modes) = &self.response.modes
            && modes
                .available_modes
                .iter()
                .any(|offered| offered.id.to_string() == *mode)
            && modes.current_mode_id.to_string() != *mode
        {
            self.conn()
                .set_session_mode(SetSessionModeRequest {
                    session_id: self.session_id.clone(),
                    mode_id: mode.clone().into(),
                    meta: None,
                })
                .await
                .map_err(|error| {
                    anyhow!("restoring session mode failed: {}", error_text(&error))
                })?;
            if let Some(modes) = &mut self.response.modes {
                modes.current_mode_id = mode.clone().into();
            }
        }
        let mut keys: Vec<_> = self
            .response
            .config_options
            .as_deref()
            .unwrap_or_default()
            .iter()
            .map(|option| {
                (
                    option.category != Some(cydonia_acp::proto::SessionConfigOptionCategory::Model),
                    option.id.to_string(),
                )
            })
            .collect();
        keys.sort();
        for (_, id) in keys {
            let Some(value) = choices.config.get(&id) else {
                continue;
            };
            let Some(option) = self
                .response
                .config_options
                .as_deref()
                .unwrap_or_default()
                .iter()
                .find(|option| option.id.to_string() == id)
            else {
                continue;
            };
            if !choices::supports(option, value) || choices::current(option) == *value {
                continue;
            }
            let response = self
                .conn()
                .set_session_config_option(SetSessionConfigOptionRequest {
                    session_id: self.session_id.clone(),
                    config_id: id.clone().into(),
                    value: value.clone(),
                    meta: None,
                })
                .await
                .map_err(|error| {
                    anyhow!(
                        "restoring session option {id} failed: {}",
                        error_text(&error)
                    )
                })?;
            self.response.config_options = Some(response.config_options);
        }
        Ok(())
    }

    /// A handle on the agent. Cheap to clone, and present for as long as
    /// anything can reach the session — the `Option` is [`Session::drop`]'s.
    fn conn(&self) -> AgentConn {
        self.conn.clone().expect("the session is being dropped")
    }

    /// Send a prompt turn. Its result arrives as [`Event::TurnDone`] —
    /// including a failure to send it at all.
    ///
    /// Pictures the message points at go along as image blocks when the agent
    /// takes them, read and encoded off the UI thread. An agent that does not
    /// still has their paths in the text.
    /// `number` is what the session is called by, named in the app's context,
    /// `team` what that says of its agent's team, and `pages` a window's answer
    /// of the app pages the user has open.
    pub fn prompt(
        &self,
        content: &str,
        number: Option<Number>,
        team: Option<String>,
        pages: Option<Answer<focus::Service>>,
        selected: Option<Answer<focus::Service>>,
    ) {
        let capabilities = &self.init.agent_capabilities.prompt_capabilities;
        let pictures = match capabilities.image {
            true => attachment::attached(content),
            false => Vec::new(),
        };
        let (cwd, built_in_mcp, embedded) = (
            self.cwd.clone(),
            self.built_in_mcp,
            capabilities.embedded_context,
        );
        let message: ContentBlock = content.to_owned().into();
        let session_id = self.session_id.clone();
        let conn = self.conn();
        let tx = self.tx.clone();
        let history_fork = self.history_fork.clone();
        let bridge = self.bridge.clone();
        runtime().spawn(async move {
            let answered = async |asked: Option<Answer<focus::Service>>| {
                tokio::time::timeout(PAGES, asked?).await.ok()?.ok()
            };
            let mut open = context::Open::default();
            let (pages, selected) = tokio::join!(answered(pages), answered(selected));
            if let Some(focus::Response::pages(pages)) = pages {
                open.pages = pages;
            }
            if let Some(focus::Response::selected(selected)) = selected {
                open.selected = selected;
            }
            // The context asks a window what it shows, which may answer on
            // the thread this was called from.
            let mut blocks = tokio::task::spawn_blocking(move || {
                context::prompt(
                    &cwd,
                    number.as_ref(),
                    team.as_deref(),
                    &open,
                    built_in_mcp,
                    embedded,
                    vec![message],
                )
            })
            .await
            .unwrap_or_default();
            if !pictures.is_empty() {
                let images = tokio::task::spawn_blocking(move || {
                    pictures
                        .iter()
                        .filter_map(|path| attachment::encode(path))
                        .map(|(data, mime)| {
                            ContentBlock::Image(ImageContent {
                                data,
                                mime_type: mime.to_owned(),
                                uri: None,
                                annotations: None,
                                meta: None,
                            })
                        })
                        .collect::<Vec<_>>()
                })
                .await
                .unwrap_or_default();
                // After the message, ahead of the app's context at the end.
                blocks.splice(1..1, images);
            }
            let request = PromptRequest::new(session_id, blocks);
            let result = match history_fork {
                Some(fork) => fork.lock().await.prompt(request).await,
                None => conn.prompt(request).await,
            };
            bridge.flush().await;
            let done = result.map(|response| response.stop_reason);
            let _ = tx.send(Event::TurnDone(done));
        });
    }

    /// Cancel the in-flight turn (`session/cancel`). The turn still ends
    /// with an [`Event::TurnDone`] carrying `StopReason::Cancelled`. Pending
    /// permission replies are the frontend's to answer `Cancelled`.
    pub fn cancel(&self) -> Result<(), Error> {
        self.conn().cancel(CancelNotification {
            session_id: self.session_id.clone(),
            meta: None,
        })
    }

    /// Switch the session mode (`session/set_mode`). Fire-and-forget:
    /// frontends validate the id against `response.modes` up front, and
    /// the agent's `CurrentModeUpdate` is the confirmation.
    pub fn set_mode(&self, mode_id: &str) {
        let request = SetSessionModeRequest {
            session_id: self.session_id.clone(),
            mode_id: mode_id.into(),
            meta: None,
        };
        let conn = self.conn();
        runtime().spawn(async move { conn.set_session_mode(request).await });
    }

    /// Set a session config option (`session/set_config_option`).
    /// Fire-and-forget like [`Self::set_mode`]: frontends validate
    /// against `response.config_options`, and the agent's
    /// `ConfigOptionUpdate` is the confirmation.
    pub fn set_config_option(&self, config_id: &str, value: SessionConfigOptionValue) {
        let request = SetSessionConfigOptionRequest {
            session_id: self.session_id.clone(),
            config_id: config_id.into(),
            value,
            meta: None,
        };
        let conn = self.conn();
        runtime().spawn(async move { conn.set_session_config_option(request).await });
    }
}

/// Convert the saved prefix to context without replaying tool executions.
pub fn history(items: &[artifact::session::chat::ChatItem]) -> Vec<HistoryEntry> {
    use artifact::session::chat::ChatItem;
    items
        .iter()
        .filter_map(|item| {
            let (role, text) = match item {
                ChatItem::User(text) => (HistoryRole::User, text.clone()),
                ChatItem::Agent(text) => (HistoryRole::Agent, text.clone()),
                ChatItem::Thinking { text, .. } => {
                    (HistoryRole::Agent, format!("Prior reasoning: {text}"))
                }
                ChatItem::Tool { label, output, .. } => {
                    (HistoryRole::Tool, format!("{label}\n{output}"))
                }
                // The tool item before it holds what the agent was answered.
                ChatItem::App(_) => return None,
                ChatItem::Process { command, output } => {
                    (HistoryRole::Tool, format!("{command}\n{output}"))
                }
                ChatItem::Notice { text, .. } => {
                    (HistoryRole::Tool, format!("Session notice: {text}"))
                }
            };
            Some(HistoryEntry {
                role,
                content: vec![text.into()],
            })
        })
        .collect()
}

#[derive(Clone)]
pub struct Bridge(mpsc::UnboundedSender<oneshot::Sender<()>>);

impl Bridge {
    pub fn spawn(mut events: acp_events::Events, tx: Sender) -> Self {
        let (flush, mut barriers) = mpsc::unbounded_channel::<oneshot::Sender<()>>();
        runtime().spawn(async move {
            loop {
                tokio::select! {
                    biased;
                    _ = tx.closed() => break,
                    event = events.recv() => match event {
                        Some(acp_events::Event::Update(notification)) => {
                            let _ = tx.send(Event::Update(notification.update));
                        }
                        Some(acp_events::Event::Permission(request, reply)) => {
                            let _ = tx.send(Event::Permission(request, reply));
                        }
                        Some(acp_events::Event::ReadTextFile(request, reply)) => {
                            match read_text_file(&request) {
                                Ok(response) => reply.send(response),
                                Err(error) => reply.fail(error),
                            }
                        }
                        Some(acp_events::Event::WriteTextFile(request, reply)) => {
                            match std::fs::write(&request.path, &request.content) {
                                Ok(()) => reply.send(WriteTextFileResponse::default()),
                                Err(error) => reply.fail(io_error(&request.path, &error)),
                            }
                        }
                        Some(_) => {}
                        None => {
                            let _ = tx.send(Event::Closed);
                            break;
                        }
                    },
                    Some(reply) = barriers.recv() => {
                        let _ = reply.send(());
                    }
                }
            }
        });
        Self(flush)
    }

    // Responses can arrive before this task forwards their preceding notifications.
    pub async fn flush(&self) {
        let (tx, rx) = oneshot::channel();
        if self.0.send(tx).is_ok() {
            let _ = rx.await;
        }
    }
}

/// Take the agent down: the connection first, then the process behind it.
///
/// `cydonia_acp::spawn` sets `kill_on_drop`, so letting the child field drop on its own
/// is an immediate SIGKILL — mid-request, if the agent was answering one.
/// Closing a session sends `session/cancel` ahead
/// of this, and the pause here is what gives that notification time to be read.
///
/// It is not a clean shutdown, and cannot be until cydonia-acp can close an agent's
/// stdin: its read loop is handed a `Peer` by value, so the write loop holding
/// stdin lives as long as the agent does, whatever this side drops. Until then
/// the kill is the only exit and the agent's stderr is where the noise goes —
/// see [`DEBUG`].
impl Drop for Session {
    fn drop(&mut self) {
        let (Some(conn), Some(mut child)) = (self.conn.take(), self.child.take()) else {
            return;
        };
        drop(conn);
        runtime().spawn(async move {
            let _ = tokio::time::timeout(SHUTDOWN_GRACE, child.wait()).await;
        });
    }
}

/// Cydonia's own server and the enabled ones of the user's, in ACP's shape.
///
/// An agent that takes MCP over HTTP reaches the user's servers through the
/// [`Gateway`]. Any other starts the ones that are commands itself and is
/// offered none that is an address.
async fn acp_mcp_servers(
    configured: &[mcp::McpServer],
    init: &InitializeResponse,
    cwd: &std::path::Path,
    record: Option<&str>,
) -> (Vec<McpServer>, bool) {
    let http = init.agent_capabilities.mcp_capabilities.http;
    // Which project this session is, and which session. Cydonia's tools then
    // take no directory, and a user's command runs in the project.
    let caller: Vec<HttpHeader> = std::iter::once(serve::project(cwd))
        .chain(record.map(serve::session))
        .map(header)
        .collect();
    let mut servers = Vec::new();
    if let Some(url) = http.then(serve::url).flatten() {
        servers.push(McpServer::Http(McpServerHttp {
            name: Server::NAME.to_owned(),
            url,
            headers: caller.clone(),
            meta: None,
        }));
    }
    let available = !servers.is_empty();
    for server in configured.iter().filter(|server| server.enabled) {
        let address = match http {
            true => Gateway::get().address(&server.name).await,
            false => None,
        };
        if let Some((url, key)) = address {
            servers.push(McpServer::Http(McpServerHttp {
                name: server.name.clone(),
                url,
                headers: caller.iter().cloned().chain([header(key)]).collect(),
                meta: None,
            }));
        } else if let Some(command) = &server.command {
            servers.push(McpServer::Stdio(McpServerStdio {
                name: server.name.clone(),
                command: command.into(),
                args: server.args.clone(),
                env: server
                    .env
                    .iter()
                    .map(|(name, value)| EnvVariable {
                        name: name.clone(),
                        value: value.clone(),
                        meta: None,
                    })
                    .collect(),
                meta: None,
            }));
        }
    }
    (servers, available)
}

fn header((name, value): (&str, String)) -> HttpHeader {
    HttpHeader {
        name: name.to_owned(),
        value,
        meta: None,
    }
}

/// Try each advertised auth method in order. Non-interactive methods
/// (API keys read from the agent's env) fail fast when unset;
/// interactive ones (OAuth) block until the user completes the flow in
/// the browser the agent opens.
async fn authenticate(conn: &AgentConn, init: &InitializeResponse) -> Result<()> {
    if init.auth_methods.is_empty() {
        return Err(anyhow!(
            "authentication required, but the agent advertises no auth methods"
        ));
    }
    let mut failures = Vec::new();
    for method in &init.auth_methods {
        let request = AuthenticateRequest {
            method_id: method.id().clone(),
            meta: None,
        };
        match conn.authenticate(request).await {
            Ok(_) => return Ok(()),
            Err(e) => failures.push(format!("{}: {}", method.name(), error_text(&e))),
        }
    }
    Err(anyhow!("authentication failed — {}", failures.join("; ")))
}

/// Read the agent's stderr to its end, a line at a time, onto the channel the
/// rest of the session runs on.
///
/// Ends when the pipe closes, which a dead process is what does — so this
/// task is also what lets the channel close behind a launch that failed, and
/// the caller stop waiting on it.
async fn drain(stderr: ChildStderr, tx: Sender) {
    let echo = std::env::var_os(DEBUG).is_some();
    let mut lines = BufReader::new(stderr).lines();
    while let Ok(Some(line)) = lines.next_line().await {
        if echo {
            eprintln!("{line}");
        }
        if tx.send(Event::Stderr(line)).is_err() {
            return;
        }
    }
}

/// Spend a loaded session's replay, keeping only what is state rather than
/// transcript.
///
/// `session/load` replays the whole conversation before it answers, and the
/// client is holding that transcript already — the replay would arrive as a
/// second copy of what is on screen. Only updates can be queued at this point,
/// because nothing else is sent until we prompt.
///
/// What survives is the one thing in a replay that is not transcript: what the
/// conversation has already spent. Nothing in ACP asks for that — it arrives
/// as a notification or not at all — so dropping it with the rest is what
/// leaves a resumed session reading empty until its next turn. The last one
/// wins, and goes back on the channel the frontend is about to read.
///
/// Stderr is left where it is. It is not part of any replay: it is this
/// launch's own process talking, and it has as much right to the transcript
/// here as anywhere.
pub fn spend_replay(events: &mut Events, tx: &Sender) {
    let mut usage = None;
    let mut kept = Vec::new();
    while let Ok(event) = events.try_recv() {
        match event {
            Event::Update(SessionUpdate::UsageUpdate(update)) => usage = Some(update),
            Event::Update(_) => {}
            other => kept.push(other),
        }
    }
    if let Some(update) = usage {
        let _ = tx.send(Event::Update(SessionUpdate::UsageUpdate(update)));
    }
    for event in kept {
        let _ = tx.send(event);
    }
}

/// One-line rendering of a JSON-RPC error (`Display` dumps a JSON blob).
pub fn error_text(e: &Error) -> String {
    match &e.data {
        Some(data) => {
            let detail = data
                .as_str()
                .map(str::to_owned)
                .unwrap_or_else(|| data.to_string());
            format!("{} — {detail}", e.message)
        }
        None => e.message.clone(),
    }
}

/// Serve `fs/read_text_file`: whole file, or 1-based `line` + `limit` window.
fn read_text_file(request: &ReadTextFileRequest) -> Result<ReadTextFileResponse, Error> {
    let content =
        std::fs::read_to_string(&request.path).map_err(|e| io_error(&request.path, &e))?;
    let content = match (request.line, request.limit) {
        (None, None) => content,
        (line, limit) => {
            let skip = line.map(|l| l.saturating_sub(1) as usize).unwrap_or(0);
            let take = limit.map(|l| l as usize).unwrap_or(usize::MAX);
            content
                .lines()
                .skip(skip)
                .take(take)
                .collect::<Vec<_>>()
                .join("\n")
        }
    };
    Ok(ReadTextFileResponse {
        content,
        meta: None,
    })
}

fn io_error(path: &std::path::Path, e: &std::io::Error) -> Error {
    Error::internal_error().data(format!("{}: {e}", path.display()))
}

/// With `CYDONIA_DEBUG=<path>` set, append every JSON-RPC line to that file.
fn debug_tap() -> Option<Tap> {
    let path = std::env::var(DEBUG).ok()?;
    Some(Arc::new(move |direction: Direction, line: &str| {
        use std::io::Write;
        if let Ok(mut f) = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(&path)
        {
            let _ = writeln!(f, "{direction:?}: {line}");
        }
    }))
}

//! The door: Streamable HTTP on loopback, one endpoint for the whole app.
//!
//! One address, and the same one next launch. The port is pinned rather than
//! asked of the system: a client keeps the URL in its own config file, and a
//! number that moved every restart would be a client that had to be told again
//! every restart. Something else holding it is answered by stepping past it,
//! not by giving up and not by drifting somewhere nobody will look.
//!
//! There is no token. A process running as this user can already write every
//! file these tools write, so a gate between them buys nothing. A *page* in a
//! browser cannot, which is why the one check here is on `Origin`: a request
//! carrying one came from somewhere with a name, and this server has no
//! business answering it.

use crate::{
    Server,
    proto::{self, Request, Status},
};
use axum::{
    Router,
    extract::{Request as HttpRequest, State},
    http::{HeaderMap, StatusCode, header},
    middleware::{self, Next},
    response::{IntoResponse, Response},
    routing::post,
};
use serde_json::Value;
use std::{
    net::{Ipv4Addr, SocketAddr},
    path::{Path, PathBuf},
    sync::Arc,
};
use tokio::{net::TcpListener, sync::oneshot};

/// Where the tools answer.
pub const PATH: &str = "/mcp";

/// The port the door prefers. Pinned so the address survives a restart, which
/// is what lets a client be configured once.
pub const PORT: u16 = 7457;

/// Which project the caller is working in, when it is working in one.
///
/// A session belongs to a project and the app knows which, so the client is
/// told on the way in rather than its model asked on every call. A caller that
/// sends none — anything configured by hand against this port — names the
/// directory it means per call instead.
pub const PROJECT: &str = "x-cydonia-project";

/// The record id of the session making the call, when a session is.
pub const SESSION: &str = "x-cydonia-session";

/// The headers a [`proto::VERSION`] request repeats its body in.
pub const VERSION_HEADER: &str = "mcp-protocol-version";
pub const METHOD_HEADER: &str = "mcp-method";
pub const NAME_HEADER: &str = "mcp-name";

/// How far past it the door will walk when something already holds one. A
/// second cydonia is the usual reason, and it takes the next number rather
/// than failing — but a walk that went on forever would land somewhere nobody
/// was told about, so it stops.
const SPAN: u16 = 16;

/// The only address this ever binds. Named here rather than passed in: a
/// server whose tools edit the user's files has no business being reachable
/// from the network, and a caller that could choose would eventually choose
/// wrong.
const HOST: Ipv4Addr = Ipv4Addr::LOCALHOST;

/// A door that is open. Dropping it closes the listener, so whatever holds it
/// decides how long it lives and nothing else has to remember.
pub struct Door {
    url: String,
    close: Option<oneshot::Sender<()>>,
}

impl Door {
    /// Where the tools are, as it goes to an agent.
    pub fn url(&self) -> &str {
        &self.url
    }
}

impl Drop for Door {
    fn drop(&mut self) {
        if let Some(close) = self.close.take() {
            let _ = close.send(());
        }
    }
}

/// Bind the pinned port and start answering, stepping past whatever is already
/// holding it — see [`PORT`] and [`SPAN`].
///
/// The error handed back is the last one, which is the honest thing to report:
/// every port in the range was refused, and the reason the last was refused is
/// as good an account as any.
pub async fn open(server: Arc<Server>) -> std::io::Result<Door> {
    let mut refused = None;
    for port in PORT..PORT.saturating_add(SPAN) {
        match open_at(port, server.clone()).await {
            Ok(door) => return Ok(door),
            Err(why) => refused = Some(why),
        }
    }
    Err(refused.unwrap_or_else(|| {
        std::io::Error::new(
            std::io::ErrorKind::AddrInUse,
            "no port in the range is free",
        )
    }))
}

/// The same, on exactly the port asked for. Zero is the system's to choose,
/// which is what a test wants and what the app never does.
pub async fn open_at(port: u16, server: Arc<Server>) -> std::io::Result<Door> {
    let listener = TcpListener::bind(SocketAddr::from((HOST, port))).await?;
    let url = format!("http://{}{PATH}", listener.local_addr()?);
    let router = Router::new()
        .route(PATH, post(call).get(no_stream).delete(no_stream))
        .layer(middleware::from_fn(local_process))
        .with_state(server);
    let (close, closed) = oneshot::channel();
    tokio::spawn(async move {
        let _ = axum::serve(listener, router)
            .with_graceful_shutdown(async {
                let _ = closed.await;
            })
            .await;
    });
    Ok(Door {
        url,
        close: Some(close),
    })
}

/// One MCP call.
async fn call(State(server): State<Arc<Server>>, headers: HeaderMap, body: String) -> Response {
    let caller = Caller::from(&headers);
    let Ok(request) = serde_json::from_str::<Request>(&body) else {
        return (StatusCode::BAD_REQUEST, "not a JSON-RPC request").into_response();
    };
    if let Err(error) = headers_agree(&headers, &request) {
        let refusal = proto::Response::fail(request.id.clone().unwrap_or(Value::Null), error);
        return (StatusCode::BAD_REQUEST, axum::Json(refusal)).into_response();
    }
    // A browser tool waits on the window, so the call may block.
    let answer = tokio::task::block_in_place(|| {
        server.handle_from(
            &request,
            caller.project.as_deref(),
            caller.session.as_deref(),
        )
    });
    match answer {
        Some(response) => {
            let status = match response.status {
                Status::Answered => StatusCode::OK,
                Status::Rejected => StatusCode::BAD_REQUEST,
                Status::Unknown => StatusCode::NOT_FOUND,
            };
            (status, axum::Json(response)).into_response()
        }
        // A notification is answered by not answering, which over HTTP is the
        // status that says so.
        None => StatusCode::ACCEPTED.into_response(),
    }
}

/// A [`proto::VERSION`] request names its revision, its method and, for a
/// call, a read or a task, what it is about, in headers as well as in its body. Each
/// header must be there and say what the body says. A request with no revision
/// in its body is [`proto::LEGACY`], which has no such headers.
fn headers_agree(headers: &HeaderMap, request: &Request) -> Result<(), proto::Error> {
    let params = request.params.as_ref();
    let Some(version) = params
        .and_then(|params| params.get("_meta"))
        .and_then(|meta| meta.get(proto::META_VERSION))
        .and_then(Value::as_str)
    else {
        return Ok(());
    };
    let name = match request.method.as_str() {
        "tools/call" => params.and_then(|params| params.get("name")),
        "resources/read" | "prompts/get" => params.and_then(|params| params.get("uri")),
        "tasks/get" | "tasks/update" | "tasks/cancel" => {
            params.and_then(|params| params.get("taskId"))
        }
        _ => None,
    }
    .and_then(Value::as_str);
    let expected = [
        (VERSION_HEADER, Some(version)),
        (METHOD_HEADER, Some(request.method.as_str())),
        (NAME_HEADER, name),
    ];
    for (header, body) in expected {
        let Some(body) = body else { continue };
        let sent = headers.get(header).and_then(|value| value.to_str().ok());
        if sent != Some(body) {
            return Err(proto::Error::new(
                proto::HEADER_MISMATCH,
                format!(
                    "Header mismatch: {header} header value '{}' does not match body value '{body}'",
                    sent.unwrap_or_default()
                ),
            ));
        }
    }
    Ok(())
}

/// Who a request says it is from, read off its [`PROJECT`] and [`SESSION`]
/// headers.
pub struct Caller {
    pub project: Option<PathBuf>,
    pub session: Option<String>,
}

impl From<&HeaderMap> for Caller {
    fn from(headers: &HeaderMap) -> Self {
        Self {
            project: headers
                .get(PROJECT)
                .and_then(|value| value.to_str().ok())
                .and_then(decoded),
            session: headers
                .get(SESSION)
                .and_then(|value| value.to_str().ok())
                .map(str::to_owned),
        }
    }
}

/// Refuse a request a web page made: one with an `Origin` header.
pub async fn local_process(request: HttpRequest, next: Next) -> Response {
    if request.headers().contains_key(header::ORIGIN) {
        return (StatusCode::FORBIDDEN, "this server is not for a browser").into_response();
    }
    next.run(request).await
}

/// The GET half of Streamable HTTP is the server's own stream, and this server
/// has nothing to push — `listChanged` is false for the same reason.
async fn no_stream() -> Response {
    (StatusCode::METHOD_NOT_ALLOWED, "this server pushes nothing").into_response()
}

// ── the project header ───────────────────────────────────────────

/// A path as the header carries it. Percent-encoded because a header value is
/// ASCII and a project called `~/文档/cydonia` is not — and because a path is
/// the one thing here that somebody else chose the bytes of.
///
/// Lossy for a path that is not UTF-8, which cydonia cannot hold anyway: the
/// projects it remembers are TOML strings in `state.toml`.
pub fn encoded(path: &Path) -> String {
    let mut out = String::new();
    for byte in path.to_string_lossy().as_bytes() {
        match byte {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'.' | b'_' | b'~' | b'/' => {
                out.push(*byte as char);
            }
            _ => out.push_str(&format!("%{byte:02X}")),
        }
    }
    out
}

/// The path back out of it. Nothing for a value that is not one, which is
/// answered by treating the caller as unbound rather than by refusing it — a
/// header we cannot read is not a call we have to reject.
fn decoded(value: &str) -> Option<PathBuf> {
    let raw = value.as_bytes();
    let mut out = Vec::with_capacity(raw.len());
    let mut at = 0;
    while at < raw.len() {
        match raw[at] {
            b'%' if at + 2 < raw.len() => {
                let hex = std::str::from_utf8(&raw[at + 1..at + 3]).ok()?;
                out.push(u8::from_str_radix(hex, 16).ok()?);
                at += 3;
            }
            byte => {
                out.push(byte);
                at += 1;
            }
        }
    }
    Some(PathBuf::from(String::from_utf8(out).ok()?))
}

//! The wire: JSON-RPC 2.0, and the envelope MCP rides in it.
//!
//! Hand-written because this is all of it — an envelope, five error codes and
//! the handful of methods [`crate::Server`] answers. What is not hand-written
//! is the HTTP underneath, which is where the bugs that are worth paying a
//! dependency to avoid actually live.
//!
//! A batch is not a shape this answers. Batching went out of the protocol with
//! the revision below, and a server that accepts an array of calls has to
//! decide what a half-failed batch means.

use serde::{Deserialize, Serialize};
use serde_json::Value;

/// The stateless revision: a request carrying it in its `_meta` is answered
/// under it, with no handshake before it.
pub const VERSION: &str = "2026-07-28";

/// The revision an `initialize` is answered with, whatever the client asked
/// for: where the versions differ the server names one it supports. A request
/// with no revision in its `_meta` is answered under it.
pub const LEGACY: &str = "2025-06-18";

/// The `_meta` keys a [`VERSION`] request carries, and the one its results do.
pub const META_VERSION: &str = "io.modelcontextprotocol/protocolVersion";
pub const META_CAPABILITIES: &str = "io.modelcontextprotocol/clientCapabilities";
pub const META_SERVER: &str = "io.modelcontextprotocol/serverInfo";

const JSONRPC: &str = "2.0";

pub const INVALID_REQUEST: i64 = -32600;
pub const METHOD_NOT_FOUND: i64 = -32601;
pub const INVALID_PARAMS: i64 = -32602;
pub const INTERNAL_ERROR: i64 = -32603;
/// A resource that is not there, under [`LEGACY`]. [`VERSION`] answers
/// [`INVALID_PARAMS`] for it.
pub const RESOURCE_NOT_FOUND: i64 = -32002;
pub const HEADER_MISMATCH: i64 = -32020;
pub const MISSING_CAPABILITY: i64 = -32021;
pub const UNSUPPORTED_VERSION: i64 = -32022;

/// One call off the wire.
#[derive(Debug, Clone, Deserialize)]
pub struct Request {
    /// Echoed back untouched. A string or a number on the wire, and nothing
    /// here reads it, so it is carried as it arrived rather than re-typed into
    /// something that would have to be turned back.
    ///
    /// Absent is what makes a frame a notification — see [`crate::Server::handle`].
    #[serde(default)]
    pub id: Option<Value>,
    pub method: String,
    #[serde(default)]
    pub params: Option<Value>,
}

impl Request {
    /// The revision this request is made under, read off its own `_meta`.
    ///
    /// `initialize`, and a request with no revision in its `_meta`, is
    /// [`Era::Legacy`]. A revision other than [`VERSION`] is refused, and so is
    /// a [`VERSION`] request that leaves out its client capabilities.
    pub fn era(&self) -> Result<Era, Error> {
        let meta = self.params.as_ref().and_then(|params| params.get("_meta"));
        let version = meta.and_then(|meta| meta.get(META_VERSION));
        if self.method == "initialize" || version.is_none() {
            return Ok(Era::Legacy);
        }
        if version.and_then(Value::as_str) != Some(VERSION) {
            return Err(
                Error::new(UNSUPPORTED_VERSION, "Unsupported protocol version")
                    .with(serde_json::json!({ "supported": [VERSION], "requested": version })),
            );
        }
        let capabilities = meta
            .and_then(|meta| meta.get(META_CAPABILITIES))
            .filter(|capabilities| capabilities.is_object())
            .ok_or_else(|| {
                Error::invalid_params(format!(
                    "_meta.{META_CAPABILITIES} is required, as an object"
                ))
            })?;
        Ok(Era::Current(Client {
            capabilities: capabilities.clone(),
        }))
    }
}

/// The revision a request is answered under.
#[derive(Debug, Clone)]
pub enum Era {
    /// [`LEGACY`]: a client that said `initialize` first.
    Legacy,
    /// [`VERSION`], and what the client said it can do on this request.
    Current(Client),
}

/// The client behind a [`VERSION`] request, as that request describes it.
#[derive(Debug, Clone)]
pub struct Client {
    pub capabilities: Value,
}

impl Client {
    /// Whether the client declared the extension named `id` on this request.
    pub fn extension(&self, id: &str) -> bool {
        self.capabilities
            .get("extensions")
            .and_then(|extensions| extensions.get(id))
            .is_some()
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct Response {
    pub jsonrpc: &'static str,
    pub id: Value,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub result: Option<Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<Error>,
    /// How a transport with statuses of its own carries this answer.
    #[serde(skip)]
    pub status: Status,
}

impl Response {
    pub fn ok(id: Value, result: Value) -> Self {
        Self {
            jsonrpc: JSONRPC,
            id,
            result: Some(result),
            error: None,
            status: Status::Answered,
        }
    }

    pub fn fail(id: Value, error: Error) -> Self {
        Self {
            jsonrpc: JSONRPC,
            id,
            result: None,
            error: Some(error),
            status: Status::Answered,
        }
    }

    pub fn status(mut self, status: Status) -> Self {
        self.status = status;
        self
    }
}

/// Whether a [`VERSION`] answer is the request's result or a refusal of the
/// request itself. Over HTTP the refusals are `400` and `404`; under
/// [`LEGACY`] every answer is [`Status::Answered`].
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Status {
    #[default]
    Answered,
    /// The request is not one this server takes: an unsupported revision, or
    /// `_meta` it needs and was not given.
    Rejected,
    /// A method this server does not serve.
    Unknown,
}

#[derive(Debug, Clone, Serialize)]
pub struct Error {
    pub code: i64,
    pub message: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub data: Option<Value>,
}

impl Error {
    pub fn new(code: i64, message: impl Into<String>) -> Self {
        Self {
            code,
            message: message.into(),
            data: None,
        }
    }

    pub fn with(mut self, data: Value) -> Self {
        self.data = Some(data);
        self
    }

    /// A method this server does not serve. Named rather than refused with a
    /// bare code so the caller can see which one it asked for.
    pub fn method_not_found(method: &str) -> Self {
        Self::new(METHOD_NOT_FOUND, format!("no method {method}"))
    }

    pub fn invalid_params(message: impl Into<String>) -> Self {
        Self::new(INVALID_PARAMS, message)
    }
}

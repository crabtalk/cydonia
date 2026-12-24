//! The server: the tools a caller is offered and the frames it answers.

use crate::{
    proto::{self, Client, Era, Error, Request, Response, Status},
    resources,
    tasks::{self, Tasks},
    tool, tools,
};
use serde_json::{Value, json};
use std::{
    path::Path,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
};
use tool::{Answer, Args, Outcome, Tool, Trouble};

/// How long a client may keep a listing or a read: not at all. What is on
/// offer follows the switches in cydonia's settings, which the user can flip
/// at any moment.
const TTL_MS: u64 = 0;

/// The extension that serves the reference documents as skills.
const SKILLS: &str = "io.modelcontextprotocol/skills";

/// What is on offer differs by caller: the project it is bound to shapes every
/// tool's schema.
const CACHE_SCOPE: &str = "private";

pub struct Server {
    /// Mounted rather than compiled in. A surface the user has switched off is
    /// one the agent must not be told about at all — a tool that is listed and
    /// refuses has already cost the turn its tokens.
    tools: Vec<&'static Tool>,
    /// Tool sets behind a switch of their own, each with the resource that
    /// documents them. Off, both are left out.
    switched: Vec<Switched>,
    /// Whether the tools that take an entry off the disk are offered.
    deletes: Arc<AtomicBool>,
    /// Whether the tools that change a project are offered.
    ///
    /// Shared and read per call rather than settled when the server is built:
    /// an agent is holding the URL, so a switch that rebound the port to take
    /// effect would be a switch that broke every live session.
    writable: Arc<AtomicBool>,
    /// The session turns a client on the tasks extension was answered with
    /// as tasks.
    tasks: Tasks,
}

struct Switched {
    tools: &'static [Tool],
    resource: &'static str,
    on: Arc<AtomicBool>,
}

impl Default for Server {
    fn default() -> Self {
        Self {
            tools: Vec::new(),
            switched: Vec::new(),
            writable: Arc::new(AtomicBool::new(true)),
            // Off, unlike writing: a caller with no switch of its own gets a
            // server that cannot empty a project.
            deletes: Arc::new(AtomicBool::new(false)),
            tasks: Tasks::default(),
        }
    }
}

impl Server {
    pub const NAME: &'static str = "cydonia";
    pub fn new() -> Self {
        Self::default()
    }

    /// A server with the tool sets that work a project and its entries:
    /// articles, canvases, designs, boards, tables, projects, sessions and the
    /// workspace.
    pub fn with_entry_tools() -> Self {
        Self::new()
            .mount(&tools::article::TOOLS)
            .mount(&tools::canvas::TOOLS)
            .mount(&tools::design::TOOLS)
            .mount(&tools::board::TOOLS)
            .mount(&tools::table::TOOLS)
            .mount(&tools::project::TOOLS)
            .mount(&tools::session::TOOLS)
            .mount(&tools::workspace::TOOLS)
            .mount(&tools::servers::TOOLS)
    }

    /// Take the write switch from whoever owns it. Without this a server is
    /// writable, which is what a caller that has no switch means.
    pub fn writable(mut self, switch: Arc<AtomicBool>) -> Self {
        self.writable = switch;
        self
    }

    /// Take the delete switch from whoever owns it. Without this a server
    /// deletes nothing, which is what a caller that has no switch means: a
    /// tool that cannot be undone is not one to be given by default.
    pub fn deletes(mut self, switch: Arc<AtomicBool>) -> Self {
        self.deletes = switch;
        self
    }

    /// The tools on offer this call.
    ///
    /// Left out of the listing rather than refused on the call — see
    /// [`Server::tools`]. A deletion is gated twice over: writing off takes
    /// the delete tools with it, because a server that may not change a
    /// project certainly may not empty one.
    fn offered(&self) -> impl Iterator<Item = &'static Tool> {
        let writable = self.writable.load(Ordering::Relaxed);
        let deletes = self.deletes.load(Ordering::Relaxed);
        let switched = self
            .switched
            .iter()
            .filter(|set| set.on.load(Ordering::Relaxed))
            .flat_map(|set| set.tools.iter());
        self.tools
            .iter()
            .copied()
            .chain(switched)
            .filter(move |tool| writable || !tool.writes)
            .filter(move |tool| (writable && deletes) || !tool.deletes)
    }

    /// Offer a set of tools. Called once per surface the features leave on.
    pub fn mount(mut self, tools: &'static [Tool]) -> Self {
        self.tools.extend(tools);
        self
    }

    /// Offer a set of tools, and the resource named `resource`, while `on`
    /// holds. Read per call, like [`Self::writable`].
    pub fn mount_switched(
        mut self,
        tools: &'static [Tool],
        resource: &'static str,
        on: Arc<AtomicBool>,
    ) -> Self {
        self.switched.push(Switched {
            tools,
            resource,
            on,
        });
        self
    }

    /// The resources no switched-on tool set shares.
    pub fn hidden(&self) -> Vec<&'static str> {
        let mut hidden: Vec<&'static str> = self
            .switched
            .iter()
            .map(|set| set.resource)
            .filter(|resource| {
                !self
                    .switched
                    .iter()
                    .any(|set| set.resource == *resource && set.on.load(Ordering::Relaxed))
            })
            .collect();
        hidden.sort_unstable();
        hidden.dedup();
        hidden
    }

    /// Answer one request, or nothing where the wire expects nothing.
    ///
    /// `at` is the project the caller was opened in, when it was opened in one
    /// — a session belongs to a project and the app knows which, so the client
    /// is told rather than the model asked. `None` is a caller that reached
    /// the port on its own and has to name a directory per call.
    ///
    /// A frame with no id is a notification whatever its method is —
    /// `notifications/initialized` is the one that arrives — and answering one
    /// is a protocol error rather than a courtesy.
    pub fn handle(&self, request: &Request, at: Option<&Path>) -> Option<Response> {
        self.handle_from(request, at, None)
    }

    /// [`Self::handle`] for a call made by the session filed under `session`.
    ///
    /// Each request is answered under the revision it names — see
    /// [`Request::era`].
    pub fn handle_from(
        &self,
        request: &Request,
        at: Option<&Path>,
        session: Option<&str>,
    ) -> Option<Response> {
        let id = request.id.clone()?;
        Some(match request.era() {
            Ok(Era::Legacy) => self.legacy(id, request, at, session),
            Ok(Era::Current(client)) => self.current(id, request, at, session, &client),
            Err(error) => Response::fail(id, error).status(Status::Rejected),
        })
    }

    /// A request under [`proto::VERSION`]: no handshake, `resultType` on every
    /// result, and the server named in each result's `_meta`.
    fn current(
        &self,
        id: Value,
        request: &Request,
        at: Option<&Path>,
        session: Option<&str>,
        client: &Client,
    ) -> Response {
        let params = request.params.as_ref();
        let hidden = self.hidden();
        let tasks = client.extension(tasks::EXTENSION);
        if request.method.starts_with("tasks/") && !tasks {
            let error = Error::new(
                proto::MISSING_CAPABILITY,
                "Missing required client capability",
            )
            .with(json!({ "requiredCapabilities": { "extensions": { tasks::EXTENSION: {} } } }));
            return Response::fail(id, error).status(Status::Rejected);
        }
        let answer = match request.method.as_str() {
            "server/discover" => Ok(Cached::Yes(json!({
                "supportedVersions": [proto::VERSION],
                "capabilities": {
                    "tools": {},
                    "resources": {},
                    "extensions": { SKILLS: {}, tasks::EXTENSION: {} },
                },
                "instructions": prompts::tool_context(at.is_some(), &hidden),
            }))),
            "tools/list" => Ok(Cached::Yes(self.list(at.is_some()))),
            "resources/list" => resources::list(params, &hidden).map(Cached::Yes),
            "resources/read" => {
                resources::read(params, &hidden)
                    .map(Cached::Yes)
                    .map_err(|error| match error.code {
                        proto::RESOURCE_NOT_FOUND => Error::invalid_params(error.message)
                            .with(json!({ "uri": params.and_then(|params| params.get("uri")) })),
                        _ => error,
                    })
            }
            "resources/templates/list" => Ok(Cached::Yes(json!({ "resourceTemplates": [] }))),
            "skills/list" => Ok(Cached::Yes(resources::skills(&hidden))),
            "skills/get" => resources::skill_at(params, &hidden).map(Cached::Yes),
            "tools/call" => match self.answer(params, at, session) {
                Ok(Ok(answer)) if tasks && answer.turn.is_some() => {
                    let turn = answer.turn.expect("checked above");
                    return Response::ok(id, self.tasks.start(turn, call_result));
                }
                Ok(outcome) => Ok(Cached::No(call_result(outcome))),
                Err(error) => Err(error),
            },
            "tasks/get" => self.tasks.get(params).map(Cached::No),
            "tasks/update" => self.tasks.update(params).map(Cached::No),
            "tasks/cancel" => self.tasks.cancel(params).map(Cached::No),
            method => {
                return Response::fail(id, Error::method_not_found(method)).status(Status::Unknown);
            }
        };
        match answer {
            Ok(answer) => Response::ok(id, answer.complete()),
            Err(error) => Response::fail(id, error),
        }
    }

    /// A request under [`proto::LEGACY`], from a client that said `initialize`.
    fn legacy(
        &self,
        id: Value,
        request: &Request,
        at: Option<&Path>,
        session: Option<&str>,
    ) -> Response {
        match request.method.as_str() {
            "initialize" => Response::ok(id, self.initialize(at)),
            "ping" => Response::ok(id, json!({})),
            "tools/list" => Response::ok(id, self.list(at.is_some())),
            "resources/list" => match resources::list(request.params.as_ref(), &self.hidden()) {
                Ok(result) => Response::ok(id, result),
                Err(error) => Response::fail(id, error),
            },
            "resources/read" => match resources::read(request.params.as_ref(), &self.hidden()) {
                Ok(result) => Response::ok(id, result),
                Err(error) => Response::fail(id, error),
            },
            "resources/templates/list" => Response::ok(id, json!({ "resourceTemplates": [] })),
            "tools/call" => match self.invoke(request.params.as_ref(), at, session) {
                Ok(result) => Response::ok(id, result),
                Err(error) => Response::fail(id, error),
            },
            method => Response::fail(id, Error::method_not_found(method)),
        }
    }

    /// Run one tool by name. The surface the tests drive, and what
    /// `tools/call` is a wire around.
    pub fn call(&self, name: &str, arguments: Value, at: Option<&Path>) -> Result<Answer, Trouble> {
        self.call_from(name, arguments, at, None)
    }

    /// [`Self::call`] for a call made by the session filed under `session`.
    pub fn call_from(
        &self,
        name: &str,
        arguments: Value,
        at: Option<&Path>,
        session: Option<&str>,
    ) -> Result<Answer, Trouble> {
        if let Some(tool) = self.offered().find(|tool| tool.name == name) {
            return (tool.call)(Args::new(&arguments, at).from_session(session));
        }
        // Withheld rather than absent, which is worth saying: the model asked
        // for something that exists and is switched off, and a flat "no such
        // tool" would have it hunting for the right name.
        if self
            .switched
            .iter()
            .any(|set| set.tools.iter().any(|tool| tool.name == name))
        {
            return Err(Trouble::Refused(format!(
                "{name} is switched off in cydonia's settings"
            )));
        }
        if let Some(tool) = self.tools.iter().find(|tool| tool.name == name) {
            // Which switch is holding it: a delete tool refused for the wrong
            // reason would have somebody turning on the wrong one.
            let why = match tool.deletes && self.writable.load(Ordering::Relaxed) {
                true => "deletes, and cydonia is set not to let agents delete",
                false => "changes the project, and cydonia is set to let agents read only",
            };
            return Err(Trouble::Refused(format!("{name} {why}")));
        }
        Err(Trouble::Invalid(format!("no tool {name}")))
    }

    fn initialize(&self, at: Option<&Path>) -> Value {
        let instructions = prompts::tool_context(at.is_some(), &self.hidden());
        let capabilities = json!({ "tools": { "listChanged": false }, "resources": {} });
        json!({
            "protocolVersion": proto::LEGACY,
            // `listChanged` is a promise to send a notification, and this
            // server has nowhere to send one from until the door grows a
            // stream. Saying false is what keeps a client from waiting for it.
            "capabilities": capabilities,
            // The app's own version. `protocolVersion` above is the spec
            // revision the client matches against, and is not ours to name.
            "serverInfo": Self::info(),
            "instructions": instructions,
        })
    }

    /// The app's own name and version. The protocol revision is the spec's,
    /// and is not ours to name here.
    fn info() -> Value {
        json!({ "name": Self::NAME, "version": env!("CARGO_PKG_VERSION") })
    }

    fn list(&self, bound: bool) -> Value {
        json!({
            "tools": self
                .offered()
                .map(|tool| json!({
                    "name": tool.name,
                    "description": tool.description,
                    "inputSchema": (tool.schema)(bound),
                }))
                .collect::<Vec<_>>(),
        })
    }

    /// `tools/call`, and the split that makes the surface usable: a malformed
    /// call is a JSON-RPC error, and a call that was fine but got no for an
    /// answer is a result carrying `isError` — which the model sees and can do
    /// something about.
    fn invoke(
        &self,
        params: Option<&Value>,
        at: Option<&Path>,
        session: Option<&str>,
    ) -> Result<Value, Error> {
        self.answer(params, at, session).map(call_result)
    }

    /// The tool's answer to a `tools/call`, or the protocol error a malformed
    /// call is.
    fn answer(
        &self,
        params: Option<&Value>,
        at: Option<&Path>,
        session: Option<&str>,
    ) -> Result<Outcome, Error> {
        let params = params.ok_or_else(|| Error::invalid_params("no params"))?;
        let name = params
            .get("name")
            .and_then(Value::as_str)
            .ok_or_else(|| Error::invalid_params("name is required, as a string"))?;
        let arguments = params
            .get("arguments")
            .cloned()
            .unwrap_or_else(|| json!({}));
        match self.call_from(name, arguments, at, session) {
            Err(Trouble::Invalid(why)) => Err(Error::invalid_params(why)),
            outcome => Ok(outcome),
        }
    }
}

/// A `tools/call` result for what a tool answered: its text and images, or
/// its refusal with `isError`.
fn call_result(outcome: Outcome) -> Value {
    match outcome {
        Ok(answer) => {
            let mut result = result(&answer.text, false);
            let content = result["content"].as_array_mut().unwrap();
            content.extend(answer.images.into_iter().map(
                |image| json!({ "type": "image", "data": image.data, "mimeType": image.mime_type }),
            ));
            result
        }
        Err(Trouble::Refused(why) | Trouble::Invalid(why)) => result(&why, true),
    }
}

/// A [`proto::VERSION`] result, and whether a client may keep it.
enum Cached {
    Yes(Value),
    No(Value),
}

impl Cached {
    /// The result as it goes out: `resultType`, the server in `_meta`, and
    /// how long a cacheable one may be kept.
    fn complete(self) -> Value {
        let (mut result, cacheable) = match self {
            Self::Yes(result) => (result, true),
            Self::No(result) => (result, false),
        };
        result["resultType"] = json!("complete");
        result["_meta"] = json!({ proto::META_SERVER: Server::info() });
        if cacheable {
            result["ttlMs"] = json!(TTL_MS);
            result["cacheScope"] = json!(CACHE_SCOPE);
        }
        result
    }
}

/// A `tools/call` result.
///
/// No `structuredContent`: no tool declares an `outputSchema`, and Claude Code
/// hands the model `structuredContent` in place of `content` when both are
/// there.
fn result(text: &str, failed: bool) -> Value {
    let mut result = json!({ "content": [{ "type": "text", "text": text }] });
    // Left out when it is false, which is what it defaults to.
    if failed {
        result["isError"] = Value::Bool(true);
    }
    result
}

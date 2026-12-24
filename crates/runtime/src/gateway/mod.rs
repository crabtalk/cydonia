//! The user's MCP servers, reached through Cydonia: one connection to each,
//! which agents call at an address here.
//!
//! The listener is this machine's alone and on a port the system chose, so an
//! address is good until Cydonia quits. It answers a request carrying the key
//! made for the run, and none from a web page.

mod entries;
mod link;
mod local;
mod login;
mod node;
mod page;
mod proxy;

use crate::{
    agent::{
        acp,
        mcp::{self, McpServer},
    },
    gateway::{
        entries::Entries,
        local::Loaded,
        login::{Login, Vault},
        node::Node,
        proxy::{Calls, Proxy},
    },
    sessions::Input,
};
use ::mcp::http::{self, Caller};
use anyhow::{Context as _, Result, anyhow};
use artifact::session::chat::AppCall;
use axum::{
    Router,
    extract::{Path as Segment, RawQuery, Request, State},
    http::{StatusCode, header},
    middleware,
    response::{IntoResponse as _, Response},
    routing::{any, get},
};
use link::Ui;
pub use link::{Link, Refused, Status};
pub use login::SignIn;
use protocol::app::App;
use rmcp::{
    model::Tool,
    transport::streamable_http_server::{
        StreamableHttpServerConfig, StreamableHttpService, session::never::NeverSessionManager,
    },
};
use std::{
    collections::HashMap,
    net::Ipv4Addr,
    path::{Path, PathBuf},
    sync::{
        Arc, Mutex, MutexGuard, OnceLock, PoisonError, RwLock,
        atomic::{AtomicU64, Ordering},
    },
};
use tokio::{
    net::TcpListener,
    sync::{Notify, mpsc::UnboundedSender},
};
use url::Url;

/// Where a server's sign-in page sends the browser back to.
const CALLBACK: &str = "/callback";

/// A place for one connection, held while it opens so callers wait for the one
/// under way.
type Slot = Arc<tokio::sync::Mutex<Option<Arc<Link>>>>;

/// What a connection is to: a server by its name, and for one that is a
/// command, the project it runs in.
#[derive(Clone, PartialEq, Eq, Hash)]
struct Key {
    name: String,
    project: Option<PathBuf>,
}

pub struct Gateway {
    /// The servers as `mcp.toml` had them when last read.
    servers: RwLock<Vec<McpServer>>,
    slots: Mutex<HashMap<Key, Slot>>,
    /// The listener's `http://127.0.0.1:<port>`, once open.
    origin: Mutex<Option<Url>>,
    /// The bearer token every request carries.
    key: String,
    /// Sign-ins waiting for the browser to come back, by their OAuth `state`.
    logins: Mutex<HashMap<String, Login>>,
    /// Where calls that have a page go: the runtime loaded last.
    calls: Mutex<Option<Calls>>,
    entries: Mutex<Entries>,
    loaded: Mutex<Vec<Loaded>>,
    /// Moved each time [`Self::apps`] may answer otherwise.
    listed: AtomicU64,
}

impl Gateway {
    pub fn get() -> &'static Self {
        static GATEWAY: OnceLock<Gateway> = OnceLock::new();
        GATEWAY.get_or_init(|| {
            // reqwest is built without a TLS provider of its own. Another one
            // installed already serves as well.
            let _ = rustls::crypto::ring::default_provider().install_default();
            Self {
                servers: RwLock::new(mcp::servers()),
                slots: Mutex::default(),
                origin: Mutex::default(),
                key: uuid::Uuid::new_v4().simple().to_string(),
                logins: Mutex::default(),
                calls: Mutex::default(),
                entries: Mutex::new(Entries::read()),
                loaded: Mutex::new(Loaded::read()),
                listed: AtomicU64::new(0),
            }
        })
    }

    /// Hand the calls that have a page to the runtime reading `sender`.
    pub(crate) fn show_in(&self, sender: UnboundedSender<Input>, wake: Arc<Notify>) {
        *self.calls.lock().unwrap_or_else(PoisonError::into_inner) = Some(Calls { sender, wake });
    }

    /// Read `mcp.toml` again. A connection to a server that changed is opened
    /// anew on its next use; one to a server gone or off is closed.
    pub fn reload(&self) {
        let servers = mcp::servers();
        {
            let mut entries = self.entries();
            for old in self.servers() {
                let same = servers.iter().any(|server| {
                    let enabled = old.enabled;
                    McpServer {
                        enabled,
                        ..server.clone()
                    } == old
                });
                if !same {
                    entries.forget(&old.name);
                }
            }
        }
        self.slots
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .retain(|key, _| {
                servers
                    .iter()
                    .any(|server| server.enabled && server.name == key.name)
            });
        *self.servers.write().unwrap_or_else(PoisonError::into_inner) = servers;
        self.relisted();
    }

    fn entries(&self) -> MutexGuard<'_, Entries> {
        self.entries.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Have the runtime look at [`Self::apps`] again.
    fn relisted(&self) {
        self.listed.fetch_add(1, Ordering::Release);
        let calls = self.calls.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(calls) = &*calls {
            calls.wake.notify_one();
        }
    }

    pub(crate) fn listed(&self) -> u64 {
        self.listed.load(Ordering::Acquire)
    }

    /// The apps the enabled servers offer, as each last listed them, and
    /// those loaded from a folder. Connects to none.
    pub fn apps(&self) -> Vec<App> {
        let entries = self.entries();
        self.servers()
            .iter()
            .filter(|server| server.enabled)
            .flat_map(|server| entries.apps(&server.name).to_vec())
            .chain(self.loaded_apps())
            .collect()
    }

    /// Take `tools` as all the server named `name` has.
    fn note(&self, name: &str, tools: &[Tool]) {
        if !self.servers().iter().any(|server| server.name == name) {
            return;
        }
        let apps = tools
            .iter()
            .filter(|tool| Ui::from(*tool).global)
            .map(|tool| App {
                server: name.to_owned(),
                tool: tool.name.to_string(),
                title: link::title(tool),
                local: None,
            })
            .collect();
        if self.entries().note(name, apps) {
            self.relisted();
        }
    }

    /// Open the app `tool` of the server named `server`, and keep what came
    /// of it.
    pub(crate) async fn open_app(&self, server: &str, tool: &str) -> Result<AppCall, String> {
        let loaded = Self::is_loaded(server);
        if loaded {
            self.reach(server).await?;
        }
        let link = self
            .link(server, None)
            .await
            .map_err(|why| why.to_string())?;
        let call = link.open_app((!loaded).then_some(tool)).await?;
        self.entries().keep(&call);
        Ok(call)
    }

    /// What opening an app last came to, while its server offers it.
    pub(crate) fn opened(&self, server: &str, tool: &str) -> Option<AppCall> {
        self.apps()
            .iter()
            .any(|app| app.server == server && app.tool == tool)
            .then(|| self.entries().opened(server, tool).cloned())?
    }

    /// Every server in `mcp.toml`, enabled or not.
    pub fn servers(&self) -> Vec<McpServer> {
        self.servers
            .read()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }

    /// Keep `server`, in place of the one named `replaces` where that is given
    /// and otherwise as a new one, whose name no other server may have.
    pub fn put(&self, server: McpServer, replaces: Option<&str>) -> Result<()> {
        let taken = self
            .servers()
            .iter()
            .any(|held| held.name == server.name && Some(held.name.as_str()) != replaces);
        if taken {
            return Err(anyhow!("There is a server named {} already.", server.name));
        }
        if let Some(old) = replaces.filter(|old| *old != server.name) {
            mcp::remove(old)?;
        }
        mcp::put(server)?;
        self.reload();
        Ok(())
    }

    /// Forget the server named `name` and its sign-in.
    pub fn remove(&self, name: &str) -> Result<()> {
        self.sign_out(name)?;
        mcp::remove(name)?;
        self.reload();
        Ok(())
    }

    /// What an agent reaches the server named `name` at, and the header its
    /// requests carry. `None` where the listener could not be opened.
    pub async fn address(&'static self, name: &str) -> Option<(String, (&'static str, String))> {
        let mut url = self.open().await.ok()?;
        url.path_segments_mut().ok()?.push(name).push("mcp");
        Some((
            url.into(),
            ("Authorization", format!("Bearer {}", self.key)),
        ))
    }

    /// The connection to the enabled server or the loaded app named `name`,
    /// opened where it is not already. A command runs in `project`, or in the
    /// home directory without one.
    pub async fn link(&self, name: &str, project: Option<&Path>) -> Result<Arc<Link>, Refused> {
        let served = match Self::is_loaded(name) {
            true => Some(self.built(name, false).await.map_err(Refused::Failed)?),
            false => None,
        };
        let server = match &served {
            Some(served) => McpServer {
                name: name.to_owned(),
                enabled: true,
                command: None,
                args: Vec::new(),
                env: Default::default(),
                // Another build of it is another server.
                url: Some(format!("{}#{}", served.url, served.digest)),
                id: None,
            },
            None => self
                .servers()
                .into_iter()
                .find(|server| server.enabled && server.name == name)
                .ok_or_else(|| Refused::Failed(format!("there is no MCP server named {name}")))?,
        };
        let project = project
            .filter(|_| server.command.is_some())
            .map(Path::to_owned);
        let slot = self
            .slots
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .entry(Key {
                name: name.to_owned(),
                project: project.clone(),
            })
            .or_default()
            .clone();
        let mut held = slot.lock().await;
        if let Some(link) = held
            .as_ref()
            .filter(|link| link.server == server && !link.is_closed())
        {
            return Ok(link.clone());
        }
        *held = None;
        let link = Arc::new(match served {
            Some(served) => Link::within(server, Node::new(served)).await?,
            None => Link::open(server, project.as_deref()).await?,
        });
        *held = Some(link.clone());
        Ok(link)
    }

    /// How the server named `name` stands, connecting to it to find out.
    pub async fn check(&self, name: &str) -> Status {
        let link = match self.link(name, None).await {
            Ok(link) => link,
            Err(refused) => return refused.into(),
        };
        match link.tools().await {
            Ok(tools) => Status::Connected {
                tools: tools.len(),
                signed_in: link.signed_in,
            },
            Err(refused) => refused.into(),
        }
    }

    /// Begin signing in to the server named `name`: the page to open in a
    /// browser, and what comes of it.
    pub async fn sign_in(&'static self, name: &str) -> Result<SignIn> {
        let url = self
            .servers()
            .into_iter()
            .find(|server| server.name == name)
            .and_then(|server| server.url)
            .with_context(|| format!("{name} is not a server that is signed in to"))?;
        let mut callback = self.open().await?;
        callback.set_path(CALLBACK);
        let (state, login, sign_in) = Login::begin(&url, callback).await?;
        let mut logins = self.logins.lock().unwrap_or_else(PoisonError::into_inner);
        logins.retain(|_, held| !held.is_abandoned());
        logins.insert(state, login);
        Ok(sign_in)
    }

    /// Forget the sign-in to the server named `name`, and close its
    /// connection.
    pub fn sign_out(&self, name: &str) -> Result<()> {
        let server = self.servers().into_iter().find(|held| held.name == name);
        if let Some(url) = server.and_then(|server| server.url) {
            Vault::new(url).forget()?;
        }
        self.close(|key| key.name == name);
        self.entries().close(name);
        Ok(())
    }

    fn close(&self, shut: impl Fn(&Key) -> bool) {
        self.slots
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .retain(|key, _| !shut(key));
    }

    fn origin(&self) -> Option<Url> {
        self.origin
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }

    /// The listener's address, opening it the first time.
    async fn open(&'static self) -> Result<Url> {
        if let Some(origin) = self.origin() {
            return Ok(origin);
        }
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).await?;
        let origin = Url::parse(&format!("http://{}", listener.local_addr()?))?;
        {
            let mut opened = self.origin.lock().unwrap_or_else(PoisonError::into_inner);
            // Another caller's listener opened meanwhile is the one in use.
            if let Some(origin) = &*opened {
                return Ok(origin.clone());
            }
            *opened = Some(origin.clone());
        }
        let router = Router::new()
            .route("/{name}/mcp", any(serve))
            .route(CALLBACK, get(landed))
            .layer(middleware::from_fn(http::local_process))
            .with_state(self);
        acp::runtime().spawn(async move {
            let _ = axum::serve(listener, router).await;
        });
        Ok(origin)
    }
}

/// One request of an agent's, passed to the server it names.
async fn serve(
    State(gateway): State<&'static Gateway>,
    Segment(name): Segment<String>,
    request: Request,
) -> Response {
    let keyed = request
        .headers()
        .get(header::AUTHORIZATION)
        .and_then(|value| value.to_str().ok())
        .is_some_and(|value| value.strip_prefix("Bearer ") == Some(gateway.key.as_str()));
    if !keyed {
        return (StatusCode::FORBIDDEN, "this address is Cydonia's agents'").into_response();
    }
    let caller = Caller::from(request.headers());
    let link = match gateway.link(&name, caller.project.as_deref()).await {
        Ok(link) => link,
        // Never a 401, which would have the agent sign in to this address.
        Err(refused) => return (StatusCode::BAD_GATEWAY, refused.to_string()).into_response(),
    };
    let calls = gateway
        .calls
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .clone();
    let proxy = Proxy {
        link,
        session: caller.session.zip(calls),
    };
    StreamableHttpService::new(
        move || Ok(proxy.clone()),
        Arc::new(NeverSessionManager::default()),
        StreamableHttpServerConfig::default()
            .with_legacy_session_mode(false)
            .with_json_response(true),
    )
    .handle(request)
    .await
    .into_response()
}

/// The browser back from a server's sign-in page.
async fn landed(State(gateway): State<&'static Gateway>, RawQuery(query): RawQuery) -> Response {
    let answer = async {
        let mut url = gateway.origin().context("no listener")?;
        url.set_path(CALLBACK);
        url.set_query(query.as_deref());
        let state = url
            .query_pairs()
            .find(|(key, _)| key == "state")
            .map(|(_, value)| value.into_owned())
            .context("the page sent no sign-in to finish")?;
        let login = gateway
            .logins
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .remove(&state)
            .context("that sign-in is over")?;
        let server = login.server().to_owned();
        login.finish(&url).await?;
        let named: Vec<String> = gateway
            .servers()
            .into_iter()
            .filter(|held| held.url.as_deref() == Some(server.as_str()))
            .map(|held| held.name)
            .collect();
        gateway.close(|key| named.contains(&key.name));
        anyhow::Ok(())
    }
    .await;
    match answer {
        Ok(()) => (StatusCode::OK, "Signed in. You can close this page.").into_response(),
        Err(why) => (
            StatusCode::BAD_REQUEST,
            format!("Not signed in: {why:#}. Try again from Cydonia's settings."),
        )
            .into_response(),
    }
}

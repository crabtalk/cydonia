//! The user's MCP servers, reached through Cydonia: one connection to each,
//! which agents call at an address here.
//!
//! The listener is this machine's alone. It is on [`PORT`], or where another
//! program holds that, on one the system chose. It answers a request carrying the key
//! made for the run, and none from a web page.

mod entries;
mod icon;
mod link;
mod login;
mod page;
mod place;
mod proxy;
mod vault;

use crate::{
    agent::{
        acp,
        mcp::{self, McpServer},
    },
    gateway::{
        entries::Entries,
        login::Login,
        proxy::{Calls, Proxy},
        vault::{Kept, Vault},
    },
    sessions::Input,
};
use ::mcp::{
    http::{self, Caller},
    rail::{self, Standing},
};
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
use futures::future;
use link::Ui;
pub use link::{Link, Refused, Status};
pub use login::{Asked, SignIn};
pub(crate) use place::Place;
use protocol::app::{App, Unopened};
use rmcp::{
    model::Tool,
    transport::streamable_http_server::{
        StreamableHttpServerConfig, StreamableHttpService, session::never::NeverSessionManager,
    },
};
use std::{
    collections::{BTreeSet, HashMap},
    hash::{DefaultHasher, Hash as _, Hasher as _},
    net::Ipv4Addr,
    path::{Path, PathBuf},
    sync::{
        Arc, Mutex, MutexGuard, OnceLock, PoisonError, RwLock,
        atomic::{AtomicU64, Ordering},
    },
    time::Duration,
};
use tokio::{
    net::TcpListener,
    sync::{Notify, OnceCell, mpsc::UnboundedSender},
};
use url::Url;

/// Where a server's sign-in page sends the browser back to.
const CALLBACK: &str = "/callback";
/// The port the listener prefers. Fixed, as a client the user makes at a server
/// is told the one address the browser comes back to.
const PORT: u16 = 7473;
/// How long [`Gateway::standings`] waits for a server.
const STANDING: Duration = Duration::from_secs(20);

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

impl Key {
    fn new(server: &McpServer, project: Option<&Path>) -> Self {
        Self {
            name: server.name.clone(),
            project: project
                .filter(|_| server.command.is_some())
                .map(Path::to_owned),
        }
    }
}

pub struct Gateway {
    /// The servers as `mcp.toml` had them when last read.
    servers: RwLock<Vec<McpServer>>,
    slots: Mutex<HashMap<Key, Slot>>,
    /// The listener's `http://127.0.0.1:<port>`, once open.
    origin: OnceCell<Url>,
    /// The bearer token every request carries.
    key: String,
    /// Sign-ins waiting for the browser to come back, by their OAuth `state`.
    logins: Mutex<HashMap<String, Login>>,
    /// Where calls that have a page go: the runtime loaded last.
    calls: Mutex<Option<Calls>>,
    entries: Mutex<Entries>,
    /// Moved each time [`Self::apps`] may answer otherwise.
    listed: AtomicU64,
    /// Moved each time what an agent starting now is offered differs from what
    /// one started before was.
    offered: AtomicU64,
    /// What agents are offered over each connection, hashed as last listed;
    /// `None` once an agent was refused there.
    tools: Mutex<HashMap<Key, Option<u64>>>,
    /// The servers that said their tools or pages changed since the last
    /// [`Self::take_changed`].
    changed: Mutex<BTreeSet<String>>,
}

/// A server not kept yet, connected to.
pub struct Reached {
    link: Link,
    tools: Vec<Tool>,
}

impl Gateway {
    pub fn get() -> &'static Self {
        static GATEWAY: OnceLock<Gateway> = OnceLock::new();
        GATEWAY.get_or_init(|| {
            // reqwest is built without a TLS provider of its own. Another one
            // installed already serves as well.
            let _ = rustls::crypto::ring::default_provider().install_default();
            Self {
                servers: RwLock::new(Self::read()),
                slots: Mutex::default(),
                origin: OnceCell::new(),
                key: uuid::Uuid::new_v4().simple().to_string(),
                logins: Mutex::default(),
                calls: Mutex::default(),
                entries: Mutex::new(Entries::read()),
                listed: AtomicU64::new(0),
                offered: AtomicU64::new(0),
                tools: Mutex::default(),
                changed: Mutex::default(),
            }
        })
    }

    /// The servers in `mcp.toml`, with the headers kept for each.
    fn read() -> Vec<McpServer> {
        let mut servers = mcp::servers();
        match Kept::read() {
            Ok(mut kept) => {
                for server in &mut servers {
                    server.headers = kept.headers.remove(&server.name).unwrap_or_default();
                }
            }
            Err(why) => eprintln!("cydonia: the headers of MCP servers: {why:#}"),
        }
        servers
    }

    /// Hand the calls that have a page to the runtime reading `sender`.
    pub(crate) fn show_in(&self, sender: UnboundedSender<Input>, wake: Arc<Notify>) {
        *self.calls.lock().unwrap_or_else(PoisonError::into_inner) = Some(Calls { sender, wake });
    }

    /// Read `mcp.toml` again. A connection to a server that changed is opened
    /// anew on its next use; one to a server gone or off is closed.
    pub fn reload(&self) {
        let servers = Self::read();
        let held = self.servers();
        let on = |servers: &[McpServer]| -> Vec<McpServer> {
            servers
                .iter()
                .filter(|held| held.enabled)
                .cloned()
                .collect()
        };
        let differs = on(&held) != on(&servers);
        {
            let mut entries = self.entries();
            for old in held {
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
        self.tools
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .retain(|key, _| {
                servers
                    .iter()
                    .any(|server| server.enabled && server.name == key.name)
            });
        *self.servers.write().unwrap_or_else(PoisonError::into_inner) = servers;
        if differs {
            self.offered.fetch_add(1, Ordering::Release);
        }
        self.relisted();
    }

    /// An agent was refused the server named `name`, so lacks its tools.
    fn missed(&self, name: &str, project: Option<&Path>) {
        let servers = self.servers();
        let Some(server) = servers
            .iter()
            .find(|server| server.enabled && server.name == name)
        else {
            return;
        };
        self.tools
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .insert(Key::new(server, project), None);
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

    /// Which offer an agent starting now is made. One made an earlier offer
    /// lacks a change to the servers or to their tools.
    pub fn offered(&self) -> u64 {
        self.offered.load(Ordering::Acquire)
    }

    /// Have the runtime tell of the server named `name`, which said its tools
    /// or pages changed.
    fn changed(&self, name: &str) {
        self.changed
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .insert(name.to_owned());
        self.relisted();
    }

    pub(crate) fn take_changed(&self) -> BTreeSet<String> {
        std::mem::take(&mut self.changed.lock().unwrap_or_else(PoisonError::into_inner))
    }

    /// The enabled servers that have pages, as each last listed them. Connects
    /// to none.
    pub fn apps(&self) -> Vec<App> {
        let entries = self.entries();
        self.servers()
            .iter()
            .filter(|server| server.enabled)
            .filter_map(|server| entries.app(&server.name).cloned())
            .collect()
    }

    /// Take `tools` as all the server at the end of `link` has.
    fn note(&self, link: &Link, tools: &[Tool]) {
        let name = link.server.name.as_str();
        if !self.servers().iter().any(|server| server.name == name) {
            return;
        }
        let mut offered: Vec<_> = tools
            .iter()
            .filter(|tool| Ui::from(*tool).model)
            .filter_map(|tool| serde_json::to_string(tool).ok())
            .collect();
        offered.sort_unstable();
        let mut hasher = DefaultHasher::new();
        offered.hash(&mut hasher);
        let hash = hasher.finish();
        let before = self
            .tools
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .insert(Key::new(&link.server, link.project.as_deref()), Some(hash));
        if before.is_some_and(|before| before != Some(hash)) {
            self.offered.fetch_add(1, Ordering::Release);
        }
        let pages = page::screens(tools);
        let info = link.info();
        let said = info.as_ref().and_then(|info| info.server_info.as_ref());
        let app = (!pages.is_empty()).then(|| App {
            server: name.to_owned(),
            title: said
                .and_then(|said| said.title.clone())
                .filter(|title| !title.trim().is_empty())
                .unwrap_or_else(|| name.to_owned()),
            icon: None,
            pages,
        });
        let icon = app
            .as_ref()
            .and(said)
            .and_then(|said| icon::Source::of(said, link.server.url.as_deref()));
        let from = icon.as_ref().map(icon::Source::name);
        let (listed, read) = {
            let mut entries = self.entries();
            let listed = entries.note(name, app, from.as_deref());
            (listed, entries.icon_from(name).map(str::to_owned))
        };
        if listed {
            self.relisted();
        }
        if let Some(icon) = icon.filter(|_| read != from) {
            let server = link.server.clone();
            acp::runtime().spawn(async move {
                let from = icon.name();
                let Some(icon) = icon.read().await else {
                    return;
                };
                let gateway = Gateway::get();
                // The server may have been changed or removed meanwhile.
                if gateway.servers().contains(&server)
                    && gateway.entries().draw(&server.name, from, icon)
                {
                    gateway.relisted();
                }
            });
        }
    }

    /// Open the page of `tool` of the server named `server`, and keep what came
    /// of it. Unless `again`, what it last came to answers, calling nothing,
    /// where the page saved its place there.
    pub(crate) async fn open_app(
        &self,
        server: &str,
        tool: &str,
        again: bool,
    ) -> Result<AppCall, Unopened> {
        let placed = |call: &AppCall| {
            Place::of(None, server, &call.id)
                .and_then(|place| place.read())
                .is_ok_and(|state| state.is_some())
        };
        if !again && let Some(call) = self.opened(server, tool).filter(placed) {
            return Ok(call);
        }
        let link = self.link(server, None).await?;
        let call = link.open_app(tool).await?;
        self.entries().keep(&call);
        Ok(call)
    }

    /// What opening a page last came to, while its server has it.
    pub(crate) fn opened(&self, server: &str, tool: &str) -> Option<AppCall> {
        self.apps()
            .iter()
            .any(|app| app.server == server && app.pages.iter().any(|page| page.tool == tool))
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
        self.vacant(&server, replaces)?;
        server.carried()?;
        Kept::change(|kept| {
            if let Some(old) = replaces {
                kept.headers.remove(old);
            }
            if !server.headers.is_empty() {
                kept.headers
                    .insert(server.name.clone(), server.headers.clone());
            }
        })?;
        if let Some(old) = replaces.filter(|old| *old != server.name) {
            mcp::remove(old)?;
        }
        mcp::put(server)?;
        self.reload();
        Ok(())
    }

    /// Refused where a server other than the one named `replaces` has
    /// `server`'s name.
    pub(crate) fn vacant(&self, server: &McpServer, replaces: Option<&str>) -> Result<()> {
        let taken = self
            .servers()
            .iter()
            .any(|held| held.name == server.name && Some(held.name.as_str()) != replaces);
        match taken {
            true => Err(anyhow!("There is a server named {} already.", server.name)),
            false => Ok(()),
        }
    }

    /// Connect to `server`, which is not kept, for [`Self::add`].
    pub async fn reach(&self, server: McpServer) -> Result<Reached, Refused> {
        self.vacant(&server, None)
            .map_err(|why| Refused::Failed(why.to_string()))?;
        let link = Link::open(server, None).await?;
        let tools = link.tools().await?;
        Ok(Reached { link, tools })
    }

    /// Keep `server` as a new one, unless what [`Self::reach`] came to is a
    /// failure, and answer how it stands.
    pub fn add(&self, server: McpServer, reached: Result<Reached, Refused>) -> Result<Status> {
        let Reached { link, tools } = match reached {
            Ok(reached) => reached,
            Err(Refused::SignIn(_)) => {
                self.put(server, None)?;
                return Ok(Status::SignIn);
            }
            Err(refused) => return Ok(refused.into()),
        };
        self.put(server.clone(), None)?;
        let stands = Status::Connected {
            tools: tools.len(),
            signed_in: link.signed_in,
        };
        let link = Arc::new(link);
        Link::keep_listed(&link);
        self.note(&link, &tools);
        self.slots
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .insert(
                Key::new(&server, None),
                Arc::new(tokio::sync::Mutex::new(Some(link))),
            );
        Ok(stands)
    }

    /// Forget the server named `name`, its headers and its sign-in.
    pub fn remove(&self, name: &str) -> Result<()> {
        self.sign_out(name)?;
        Kept::change(|kept| {
            kept.headers.remove(name);
        })?;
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

    /// The connection to the enabled server named `name`, opened where it is
    /// not already. A command runs in `project`, or in the home directory
    /// without one.
    pub async fn link(&self, name: &str, project: Option<&Path>) -> Result<Arc<Link>, Refused> {
        let server = self
            .servers()
            .into_iter()
            .find(|server| server.enabled && server.name == name)
            .ok_or_else(|| Refused::Failed(format!("there is no MCP server named {name}")))?;
        let key = Key::new(&server, project);
        let project = key.project.clone();
        let slot = self
            .slots
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .entry(key)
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
        let link = Arc::new(Link::open(server, project).await?);
        Link::keep_listed(&link);
        *held = Some(link.clone());
        Ok(link)
    }

    /// How the server named `name` stands, connecting to it to find out, as
    /// [`Self::link`] does.
    pub async fn check(&self, name: &str, project: Option<&Path>) -> Status {
        let link = match self.link(name, project).await {
            Ok(link) => link,
            Err(refused) => return refused.into(),
        };
        // The list as it is now, whatever time the server gave the last one.
        link.client.clear_response_cache().await;
        match link.tools().await {
            Ok(tools) => Status::Connected {
                tools: tools.len(),
                signed_in: link.signed_in,
            },
            Err(refused) => refused.into(),
        }
    }

    /// How every server stands, in `mcp.toml`'s order. One that takes longer
    /// than [`STANDING`] goes on connecting.
    pub(crate) async fn standings(&'static self, project: Option<PathBuf>) -> Vec<rail::Server> {
        let standing = |server: McpServer| {
            let project = project.clone();
            async move {
                let host = server.url.is_some().then(|| server.host());
                let name = server.name;
                if !server.enabled {
                    return rail::Server {
                        name,
                        host,
                        standing: Standing::Off,
                    };
                }
                let asked = name.clone();
                let checked = acp::runtime()
                    .spawn(async move { self.check(&asked, project.as_deref()).await });
                let standing = match tokio::time::timeout(STANDING, checked).await {
                    Ok(Ok(Status::Connected { tools, .. })) => Standing::Connected { tools },
                    Ok(Ok(Status::SignIn)) => Standing::SignIn,
                    Ok(Ok(Status::Failed(why))) => Standing::Failed(why),
                    Ok(Err(why)) => Standing::Failed(why.to_string()),
                    Err(_) => Standing::Connecting,
                };
                rail::Server {
                    name,
                    host,
                    standing,
                }
            }
        };
        future::join_all(self.servers().into_iter().map(standing)).await
    }

    /// Where the browser comes back to after a sign-in: the address a client
    /// the user makes at a server is given.
    pub fn callback() -> String {
        format!("http://{}:{PORT}{CALLBACK}", Ipv4Addr::LOCALHOST)
    }

    /// Begin signing in to the server named `name`: the page to open in a
    /// browser, and what comes of it.
    pub async fn sign_in(&'static self, name: &str) -> Result<Asked> {
        let server = self
            .servers()
            .into_iter()
            .find(|server| server.name == name)
            .with_context(|| format!("there is no MCP server named {name}"))?;
        let url = server
            .url
            .as_deref()
            .with_context(|| format!("{name} is not a server that is signed in to"))?;
        if !server.is_private() {
            return Err(anyhow!(
                "Signing in takes an https:// address, or one on this computer."
            ));
        }
        let mut callback = self.open().await?;
        callback.set_path(CALLBACK);
        if server.client_id.is_some() && callback.as_str() != Self::callback() {
            return Err(anyhow!(
                "Another program is using port {PORT}, which {name}'s sign-in comes back to. Quit it and start Cydonia again."
            ));
        }
        let begun = Login::begin(url, server.client_id.as_deref(), callback).await?;
        let Some((state, login, sign_in)) = begun else {
            return Ok(Asked::ClientId);
        };
        let mut logins = self.logins.lock().unwrap_or_else(PoisonError::into_inner);
        logins.retain(|_, held| !held.is_abandoned());
        logins.insert(state, login);
        Ok(Asked::Begun(sign_in))
    }

    /// Forget the sign-in to the server named `name`, and close its
    /// connection.
    pub fn sign_out(&self, name: &str) -> Result<()> {
        let server = self.servers().into_iter().find(|held| held.name == name);
        if let Some(url) = server.and_then(|server| server.url) {
            Vault { server: url }.forget()?;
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

    /// The listener's address, opening it the first time.
    async fn open(&'static self) -> Result<Url> {
        self.origin.get_or_try_init(|| self.listen()).await.cloned()
    }

    async fn listen(&'static self) -> Result<Url> {
        let listener = match TcpListener::bind((Ipv4Addr::LOCALHOST, PORT)).await {
            Ok(listener) => listener,
            Err(_) => TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).await?,
        };
        let origin = Url::parse(&format!("http://{}", listener.local_addr()?))?;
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
        Err(refused) => {
            gateway.missed(&name, caller.project.as_deref());
            return (StatusCode::BAD_GATEWAY, refused.to_string()).into_response();
        }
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
        let mut url = gateway.origin.get().cloned().context("no listener")?;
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

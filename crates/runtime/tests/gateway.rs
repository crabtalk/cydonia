use artifact::{
    session::chat::{AppData, ChatItem},
    testing::Scratch,
};
use axum::{
    Form, Json, Router,
    extract::{Request, State},
    http::{StatusCode, header},
    middleware::{self, Next},
    response::{IntoResponse, Response},
    routing::{get, post},
};
use cydonia_runtime::{
    Runtime,
    agent::{acp, mcp::McpServer},
    gateway::{Asked, Gateway, Status},
};
use protocol::{
    app::{App, Event, Screen},
    apps,
    sessions::Handler as _,
};
use rmcp::{
    ErrorData, RoleClient, RoleServer, ServerHandler, ServiceExt as _,
    model::{
        CallToolRequestParams, CallToolResponse, CallToolResult, ContentBlock, Icon,
        Implementation, ListToolsResult, PaginatedRequestParams, ReadResourceRequestParams,
        ReadResourceResponse, ReadResourceResult, ServerCapabilities, ServerConfig,
        SubscriptionFilter, Tool,
    },
    service::{RequestContext, RunningService, SubscriptionContext},
    transport::{
        StreamableHttpClientTransport, StreamableHttpServerConfig, StreamableHttpService,
        streamable_http_client::StreamableHttpClientTransportConfig,
        streamable_http_server::session::local::LocalSessionManager,
    },
};
use serde_json::{Value, json};
use std::{collections::HashMap, net::Ipv4Addr, sync::Arc, time::Duration};
use tokio::net::TcpListener;

const UI: &str = "io.modelcontextprotocol/ui";
const TOKEN: &str = "let-me-in";
/// A PNG of one pixel.
const ICON: &str = "data:image/png;base64,iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mNk+M9QDwADhgGAWjR9awAAAABJRU5ErkJggg==";

/// A server with two pages, a tool for anyone, one for its own pages and one
/// for agents.
#[derive(Clone)]
struct Upstream;

impl ServerHandler for Upstream {
    fn get_info(&self) -> ServerConfig {
        ServerConfig::new(
            ServerCapabilities::builder()
                .enable_tools()
                .enable_resources()
                .build(),
        )
        .with_server_info(
            Implementation::new("up", "1.0.0")
                .with_title("Upstream")
                .with_icons(vec![
                    Icon::new("https://elsewhere.test/icon.png"),
                    Icon::new(ICON),
                ]),
        )
    }

    async fn list_tools(
        &self,
        _: Option<PaginatedRequestParams>,
        _: RequestContext<RoleServer>,
    ) -> Result<ListToolsResult, ErrorData> {
        let tool = |name: &str, meta: Value| -> Tool {
            serde_json::from_value(json!({
                "name": name, "inputSchema": { "type": "object" }, "_meta": meta,
            }))
            .unwrap()
        };
        Ok(ListToolsResult::with_all_items(vec![
            tool("filter", json!({ "ui": { "resourceUri": "ui://up/page" } })),
            tool("issue", json!({ "ui": { "resourceUri": "ui://up/issue" } })),
            tool(
                "echo",
                json!({ "ui": {
                    "resourceUri": "ui://up/page",
                    "entrypoints": ["odd", { "type": "thread" }, { "type": "global" }],
                } }),
            ),
            tool("page_only", json!({ "ui": { "visibility": ["app"] } })),
            tool("model_only", json!({ "ui": { "visibility": ["model"] } })),
        ]))
    }

    async fn read_resource(
        &self,
        read: ReadResourceRequestParams,
        _: RequestContext<RoleServer>,
    ) -> Result<ReadResourceResponse, ErrorData> {
        let answer: ReadResourceResult = serde_json::from_value(json!({ "contents": [{
            "uri": read.uri, "mimeType": "text/html;profile=mcp-app", "text": "<p>hi</p>",
            "_meta": { "ui": {
                "prefersBorder": false,
                "csp": { "connectDomains": ["https://a.test"] },
            } },
        }] }))
        .unwrap();
        Ok(ReadResourceResponse::Complete(answer))
    }

    /// Answers the arguments, the caller's `_meta` and whether it renders
    /// pages.
    async fn call_tool(
        &self,
        call: CallToolRequestParams,
        context: RequestContext<RoleServer>,
    ) -> Result<CallToolResponse, ErrorData> {
        let renders = context
            .client_capabilities()
            .and_then(|held| held.extensions)
            .is_some_and(|held| held.contains_key(UI));
        let mut result = CallToolResult::success(vec![ContentBlock::text(call.name.to_string())]);
        result.structured_content = Some(json!({
            "arguments": call.arguments,
            "use": context.meta.0.get("claudecode/toolUseId"),
            "renders": renders,
        }));
        Ok(CallToolResponse::Complete(result))
    }
}

/// Serve [`Upstream`] on a free port, behind OAuth where `guarded`, and answer
/// its address.
async fn upstream(guarded: bool) -> String {
    served(guarded.then_some(Guard::SignIn)).await
}

/// What a server asks of whoever calls it.
#[derive(Clone, Copy, PartialEq)]
enum Guard {
    SignIn,
    /// A sign-in, from a client the user made there.
    OwnClient,
    /// A header.
    Key,
}

async fn served(guarded: Option<Guard>) -> String {
    let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).await.unwrap();
    let origin = format!("http://{}", listener.local_addr().unwrap());
    let mcp = StreamableHttpService::new(
        || Ok(Upstream),
        Arc::new(LocalSessionManager::default()),
        StreamableHttpServerConfig::default(),
    );
    let mut router = Router::new().route_service("/mcp", mcp);
    match guarded {
        None => {}
        Some(Guard::Key) => router = router.layer(middleware::from_fn(keyed)),
        Some(guarded) => {
            router = router
                .layer(middleware::from_fn_with_state(origin.clone(), guard))
                .merge(authority(&origin, guarded == Guard::SignIn));
        }
    }
    tokio::spawn(async move { axum::serve(listener, router).await });
    format!("{origin}/mcp")
}

async fn keyed(request: Request, next: Next) -> Response {
    match request
        .headers()
        .get("x-api-key")
        .is_some_and(|key| key == TOKEN)
    {
        true => next.run(request).await,
        false => StatusCode::FORBIDDEN.into_response(),
    }
}

async fn guard(State(origin): State<String>, request: Request, next: Next) -> Response {
    let bearer = format!("Bearer {TOKEN}");
    if request
        .headers()
        .get(header::AUTHORIZATION)
        .is_some_and(|held| held == bearer.as_str())
    {
        return next.run(request).await;
    }
    let challenge =
        format!("Bearer resource_metadata=\"{origin}/.well-known/oauth-protected-resource/mcp\"");
    (
        StatusCode::UNAUTHORIZED,
        [(header::WWW_AUTHENTICATE, challenge)],
    )
        .into_response()
}

/// An authorization server that trades the code `good` for [`TOKEN`], and
/// registers clients where `registers`.
fn authority(origin: &str, registers: bool) -> Router {
    let resource = json!({
        "resource": format!("{origin}/mcp"), "authorization_servers": [origin],
    });
    let mut server = json!({
        "issuer": origin,
        "authorization_endpoint": format!("{origin}/authorize"),
        "token_endpoint": format!("{origin}/token"),
        "response_types_supported": ["code"],
        "code_challenge_methods_supported": ["S256"],
    });
    if registers {
        server["registration_endpoint"] = json!(format!("{origin}/register"));
    }
    Router::new()
        .route(
            "/.well-known/oauth-protected-resource/mcp",
            get(|| async { Json(resource) }),
        )
        .route(
            "/.well-known/oauth-authorization-server",
            get(|| async { Json(server) }),
        )
        .route(
            "/register",
            post(|Json(mut asked): Json<Value>| async move {
                asked["client_id"] = json!("client");
                (StatusCode::CREATED, Json(asked))
            }),
        )
        .route(
            "/token",
            post(|Form(asked): Form<HashMap<String, String>>| async move {
                match asked.get("code").map(String::as_str) {
                    Some("good") => Json(json!({ "access_token": TOKEN, "token_type": "Bearer" }))
                        .into_response(),
                    _ => (
                        StatusCode::BAD_REQUEST,
                        Json(json!({ "error": "invalid_grant" })),
                    )
                        .into_response(),
                }
            }),
        )
}

/// Connect to `name` as an agent does.
async fn agent(name: &str) -> RunningService<RoleClient, ()> {
    agent_in(name, None).await
}

/// Connect to `name` as the agent of the session filed as `session` does.
async fn agent_in(name: &str, session: Option<&str>) -> RunningService<RoleClient, ()> {
    let (url, (_, key)) = Gateway::get().address(name).await.unwrap();
    let mut config = StreamableHttpClientTransportConfig::with_uri(url);
    config.auth_header = key.strip_prefix("Bearer ").map(str::to_owned);
    if let Some(session) = session {
        config.custom_headers.insert(
            header::HeaderName::from_static(mcp::http::SESSION),
            session.parse().unwrap(),
        );
    }
    ().serve(StreamableHttpClientTransport::from_config(config))
        .await
        .unwrap()
}

#[test]
fn an_agent_reaches_a_server_through_the_gateway() {
    let _home = Scratch::config_home("gateway");
    acp::runtime().block_on(async {
        let url = upstream(false).await;
        let gateway = Gateway::get();
        gateway
            .put(McpServer::parse("up", &url).unwrap(), None)
            .unwrap();
        let agent = agent("up").await;

        let tools = agent.list_all_tools().await.unwrap();
        let names: Vec<_> = tools.iter().map(|tool| tool.name.as_ref()).collect();
        assert_eq!(names, ["filter", "issue", "echo", "model_only"]);
        assert!(
            agent
                .call_tool(CallToolRequestParams::new("page_only"))
                .await
                .is_err()
        );

        let mut call = CallToolRequestParams::new("echo")
            .with_arguments(json!({ "a": 1 }).as_object().unwrap().clone());
        let mut meta = rmcp::model::RequestMetaObject::new();
        meta.0.insert("claudecode/toolUseId".into(), json!("use-1"));
        call.meta = Some(meta);
        let answer = agent.call_tool(call).await.unwrap();
        assert_eq!(
            answer.structured_content,
            Some(json!({ "arguments": { "a": 1 }, "use": "use-1", "renders": true }))
        );

        let (url, _) = gateway.address("up").await.unwrap();
        let unkeyed = ().serve(StreamableHttpClientTransport::from_uri(url)).await;
        assert!(unkeyed.is_err());
    });
}

#[test]
fn a_call_with_a_page_is_shown_in_its_session_and_the_page_calls_its_server() {
    let _home = Scratch::config_home("gateway-page");
    let scratch = Scratch::new("gateway-page");
    acp::runtime().block_on(async {
        let mut runtime = Runtime::load();
        let url = upstream(false).await;
        Gateway::get()
            .put(McpServer::parse("up", &url).unwrap(), None)
            .unwrap();
        let record = serde_json::from_value(json!({
            "id": "shown", "agent": "test", "title": "", "name": null, "updated": 1, "items": [],
        }))
        .unwrap();
        let entry = serde_json::from_value(json!({ "id": "test", "name": "", "command": "false" }));
        let id = runtime.restore(
            scratch.path().to_path_buf(),
            entry.unwrap(),
            Ok(record),
            None,
        );
        let call = CallToolRequestParams::new("echo")
            .with_arguments(json!({ "a": 1 }).as_object().unwrap().clone());
        agent_in("up", Some("other"))
            .await
            .call_tool(call.clone())
            .await
            .unwrap();
        agent_in("up", Some("shown"))
            .await
            .call_tool(call)
            .await
            .unwrap();
        runtime.poll();
        let [ChatItem::App(shown)] = runtime.session(id).unwrap().items.as_slice() else {
            panic!("the call is not in its session alone");
        };
        assert_eq!((shown.server.as_str(), shown.tool.as_str()), ("up", "echo"));
        // The session holds the call, and what it answered is read apart.
        assert_eq!(shown.data, None);
        let (call, uri) = (shown.id.clone(), shown.page.clone());
        let data = called(&mut runtime, id, &call).await.unwrap();
        assert_eq!(data.input, r#"{"a":1}"#);
        let result: Value = serde_json::from_str(&data.result).unwrap();
        assert_eq!(result["structuredContent"]["arguments"], json!({ "a": 1 }));

        runtime.take();
        apps::Handler::page(&mut runtime, "up".into(), None, uri, 1);
        let Event::Page { ticket: 1, page } = answer(&mut runtime).await else {
            panic!("not the page");
        };
        let page = page.unwrap();
        assert_eq!(page.html, "<p>hi</p>");
        assert_eq!(page.reach.connect, ["https://a.test"]);
        assert_eq!(page.border, Some(false));

        for (method, params, allowed) in [
            ("tools/call", json!({ "name": "page_only" }), true),
            ("tools/call", json!({ "name": "model_only" }), false),
            ("tools/call", json!({ "name": "unlisted" }), false),
            ("sampling/createMessage", json!({}), false),
        ] {
            let (method, params) = (method.to_owned(), params.to_string());
            apps::Handler::request(&mut runtime, "up".into(), None, method, params.clone(), 2);
            let Event::Answered { ticket: 2, answer } = answer(&mut runtime).await else {
                panic!("not the answer");
            };
            assert_eq!(answer.is_ok(), allowed, "{params}: {answer:?}");
        }

        // What the page saves is its own call's, and goes with the session.
        let call = runtime
            .session(id)
            .unwrap()
            .items
            .iter()
            .find_map(|item| match item {
                ChatItem::App(call) => Some(call.id.clone()),
                _ => None,
            });
        let call = call.unwrap();
        let place = Some(r#"{"open":"TRK-218"}"#.to_owned());
        save_place(&mut runtime, Some(id), &call, place.clone())
            .await
            .unwrap();
        assert_eq!(placed(&mut runtime, Some(id), &call).await, Ok(place));
        assert_eq!(placed(&mut runtime, None, &call).await, Ok(None));
        assert_eq!(placed(&mut runtime, Some(id), "other").await, Ok(None));
        assert!(placed(&mut runtime, Some(id), "").await.is_err());
        let kept = || {
            let dir = cydonia_runtime::config::data_dir()
                .unwrap()
                .join("app-places");
            std::fs::read_dir(dir).unwrap().count()
        };
        assert_eq!(kept(), 1);
        runtime.delete(id);
        runtime.settle_writes();
        assert_eq!(kept(), 0);
    });
}

async fn called(runtime: &mut Runtime, session: u64, call: &str) -> Result<AppData, String> {
    apps::Handler::data(runtime, session, call.into(), 5);
    match answer(runtime).await {
        Event::Data { ticket: 5, data } => data,
        other => panic!("{other:?}"),
    }
}

async fn save_place(
    runtime: &mut Runtime,
    session: Option<u64>,
    call: &str,
    state: Option<String>,
) -> Result<(), String> {
    apps::Handler::save_place(runtime, session, "up".into(), call.into(), state, 3);
    match answer(runtime).await {
        Event::PlaceSaved { ticket: 3, saved } => saved,
        other => panic!("{other:?}"),
    }
}

async fn placed(
    runtime: &mut Runtime,
    session: Option<u64>,
    call: &str,
) -> Result<Option<String>, String> {
    apps::Handler::placed(runtime, session, "up".into(), call.into(), 4);
    match answer(runtime).await {
        Event::Placed { ticket: 4, state } => state,
        other => panic!("{other:?}"),
    }
}

/// The next answer to a call of `apps`, within five seconds.
async fn answer(runtime: &mut Runtime) -> Event {
    heard(runtime, |event| event.ticket().is_some()).await
}

/// The next event `wanted` takes.
async fn heard(runtime: &mut Runtime, wanted: impl Fn(&Event) -> bool) -> Event {
    let wake = runtime.waker();
    tokio::time::timeout(Duration::from_secs(5), async {
        loop {
            runtime.poll();
            if let Some(event) = runtime.take().apps.into_iter().rev().find(&wanted) {
                return event;
            }
            wake.notified().await;
        }
    })
    .await
    .expect("no answer")
}

#[test]
fn an_app_opens_by_hand_and_what_it_answered_is_kept() {
    let _home = Scratch::config_home("gateway-apps");
    acp::runtime().block_on(async {
        let mut runtime = Runtime::load();
        let url = upstream(false).await;
        let gateway = Gateway::get();
        gateway
            .put(McpServer::parse("up", &url).unwrap(), None)
            .unwrap();
        runtime.poll();
        runtime.take();
        gateway.check("up", None).await;
        // Each page once, by the tool the user may open it with where one is.
        let page = |tool: &str, direct| Screen {
            tool: tool.into(),
            title: tool.into(),
            direct,
        };
        let up = |icon| App {
            server: "up".into(),
            title: "Upstream".into(),
            icon,
            pages: vec![page("echo", true), page("issue", false)],
        };
        // The icon follows once it is read.
        let icon = loop {
            let Event::Listed(apps) =
                heard(&mut runtime, |event| matches!(event, Event::Listed(_))).await
            else {
                panic!("not the listing");
            };
            let icon = apps[0].icon.clone();
            assert_eq!(apps, [up(icon.clone())]);
            if let Some(icon) = icon {
                break icon;
            }
        };
        gateway.check("up", None).await;
        assert_eq!(gateway.apps(), [up(Some(icon))]);

        let ask = async |runtime: &mut Runtime, tool: &str, kept: bool| {
            match kept {
                true => apps::Handler::kept(runtime, "up".into(), tool.into(), 1),
                false => apps::Handler::open(runtime, "up".into(), tool.into(), false, 1),
            }
            match answer(runtime).await {
                Event::Opened { call, .. } => call.ok(),
                Event::Kept { call, .. } => call,
                other => panic!("{other:?}"),
            }
        };
        assert_eq!(ask(&mut runtime, "echo", true).await, None);
        assert_eq!(ask(&mut runtime, "page_only", false).await, None);
        assert_eq!(ask(&mut runtime, "issue", false).await, None);
        let opened = ask(&mut runtime, "echo", false).await.unwrap();
        assert_eq!(opened.data.as_ref().unwrap().input, "{}");
        assert_eq!(ask(&mut runtime, "echo", true).await, Some(opened.clone()));

        // One that saved its place is returned to, until it is opened again.
        let place = Some("{}".to_owned());
        assert_ne!(
            ask(&mut runtime, "echo", false).await.unwrap().id,
            opened.id
        );
        let opened = ask(&mut runtime, "echo", true).await.unwrap();
        save_place(&mut runtime, None, &opened.id, place.clone())
            .await
            .unwrap();
        assert_eq!(ask(&mut runtime, "echo", false).await, Some(opened.clone()));
        assert_eq!(
            placed(&mut runtime, None, &opened.id).await,
            Ok(place.clone())
        );
        apps::Handler::open(&mut runtime, "up".into(), "echo".into(), true, 1);
        let Event::Opened {
            call: Ok(again), ..
        } = answer(&mut runtime).await
        else {
            panic!("not opened again");
        };
        assert_ne!(again.id, opened.id);
        assert_eq!(placed(&mut runtime, None, &opened.id).await, Ok(None));
        save_place(&mut runtime, None, &again.id, place)
            .await
            .unwrap();

        // Whoever signs in next is not shown it.
        gateway.sign_out("up").unwrap();
        assert_eq!(ask(&mut runtime, "echo", true).await, None);
        assert_eq!(placed(&mut runtime, None, &again.id).await, Ok(None));
        gateway.remove("up").unwrap();
        assert_eq!(gateway.apps(), []);
    });
}

/// A server whose one tool is described anew at each change, telling whoever
/// subscribed.
#[derive(Clone)]
struct Shifting(tokio::sync::watch::Sender<u32>);

impl ServerHandler for Shifting {
    fn get_info(&self) -> ServerConfig {
        ServerConfig::new(
            ServerCapabilities::builder()
                .enable_tools()
                .enable_tool_list_changed()
                .build(),
        )
    }

    async fn list_tools(
        &self,
        _: Option<PaginatedRequestParams>,
        _: RequestContext<RoleServer>,
    ) -> Result<ListToolsResult, ErrorData> {
        let tool: Tool = serde_json::from_value(json!({
            "name": "now",
            "description": self.0.borrow().to_string(),
            "inputSchema": { "type": "object" },
        }))
        .unwrap();
        Ok(ListToolsResult::with_all_items(vec![tool]))
    }

    fn accepted_subscription_filter(
        &self,
        requested: &SubscriptionFilter,
    ) -> Option<SubscriptionFilter> {
        Some(requested.clone())
    }

    async fn listen(&self, context: SubscriptionContext) -> Result<(), ErrorData> {
        let mut shifts = self.0.subscribe();
        shifts.mark_changed();
        while shifts.changed().await.is_ok() {
            let _ = context.sink().notify_tool_list_changed().await;
        }
        Ok(())
    }
}

#[test]
fn a_change_a_server_tells_of_reaches_agents_and_its_open_pages() {
    let _home = Scratch::config_home("gateway-changes");
    acp::runtime().block_on(async {
        let shifting = Shifting(tokio::sync::watch::channel(0).0);
        let handler = shifting.clone();
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).await.unwrap();
        let url = format!("http://{}/mcp", listener.local_addr().unwrap());
        let mcp = StreamableHttpService::new(
            move || Ok(handler.clone()),
            Arc::new(LocalSessionManager::default()),
            StreamableHttpServerConfig::default(),
        );
        let router = Router::new().route_service("/mcp", mcp);
        tokio::spawn(async move { axum::serve(listener, router).await });

        let mut runtime = Runtime::load();
        let gateway = Gateway::get();
        gateway
            .put(McpServer::parse("shifting", &url).unwrap(), None)
            .unwrap();
        gateway.check("shifting", None).await;
        let changed = async |runtime: &mut Runtime| {
            let changed = Event::Changed("shifting".into());
            heard(runtime, |event| *event == changed).await;
        };
        // The one it sends as it is subscribed to: nothing differs.
        let offered = gateway.offered();
        changed(&mut runtime).await;
        gateway.check("shifting", None).await;
        assert_eq!(gateway.offered(), offered);

        shifting.0.send_replace(1);
        changed(&mut runtime).await;
        assert_ne!(gateway.offered(), offered);
    });
}

#[test]
fn a_guarded_server_is_reached_once_signed_in() {
    let home = Scratch::config_home("gateway-login");
    acp::runtime().block_on(async {
        let url = upstream(true).await;
        let gateway = Gateway::get();
        gateway
            .put(McpServer::parse("guarded", &url).unwrap(), None)
            .unwrap();
        assert_eq!(gateway.check("guarded", None).await, Status::SignIn);

        let back = async |code: &str| {
            let Asked::Begun(sign_in) = gateway.sign_in("guarded").await.unwrap() else {
                panic!("asked for a client ID");
            };
            let page = url::Url::parse(&sign_in.url).unwrap();
            let asked: HashMap<_, _> = page.query_pairs().into_owned().collect();
            let mut callback = url::Url::parse(&asked["redirect_uri"]).unwrap();
            callback
                .query_pairs_mut()
                .append_pair("code", code)
                .append_pair("state", &asked["state"]);
            reqwest::get(callback).await.unwrap();
            sign_in.done.await.unwrap()
        };
        assert!(back("bad").await.is_err());
        assert_eq!(gateway.check("guarded", None).await, Status::SignIn);
        assert_eq!(back("good").await, Ok(()));
        let connected = Status::Connected {
            tools: 5,
            signed_in: true,
        };
        assert_eq!(gateway.check("guarded", None).await, connected);
        assert_eq!(
            agent("guarded").await.list_all_tools().await.unwrap().len(),
            4
        );

        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt as _;
            let kept = cydonia_runtime::config::dir()
                .unwrap()
                .join("mcp-tokens.json");
            let mode = std::fs::metadata(kept).unwrap().permissions().mode();
            assert_eq!(mode & 0o777, 0o600);
        }
        gateway.sign_out("guarded").unwrap();
        assert_eq!(gateway.check("guarded", None).await, Status::SignIn);
    });
    drop(home);
}

#[test]
fn a_server_that_registers_no_client_asks_for_one() {
    let _home = Scratch::config_home("gateway-client");
    acp::runtime().block_on(async {
        let url = served(Some(Guard::OwnClient)).await;
        let gateway = Gateway::get();
        let server = McpServer::parse("own", &url).unwrap();
        gateway.put(server, None).unwrap();
        assert!(matches!(gateway.sign_in("own").await, Ok(Asked::ClientId)));
    });
}

#[test]
fn a_server_is_added_once_it_answers_and_its_headers_are_kept_apart() {
    let _home = Scratch::config_home("gateway-keys");
    acp::runtime().block_on(async {
        let url = served(Some(Guard::Key)).await;
        let gateway = Gateway::get();
        let mut server = McpServer::parse("keyed", &url).unwrap();
        let add = async |server: &McpServer| {
            let reached = gateway.reach(server.clone()).await;
            gateway.add(server.clone(), reached)
        };
        assert!(matches!(add(&server).await, Ok(Status::Failed(_))));
        assert_eq!(gateway.servers(), []);

        server.headers.insert("X-Api-Key".into(), TOKEN.into());
        let connected = Status::Connected {
            tools: 5,
            signed_in: false,
        };
        assert_eq!(add(&server).await.unwrap(), connected);
        gateway.reload();
        assert_eq!(gateway.servers(), [server.clone()]);
        assert_eq!(gateway.check("keyed", None).await, connected);
        let listed = cydonia_runtime::config::dir().unwrap().join("mcp.toml");
        assert!(!std::fs::read_to_string(listed).unwrap().contains(TOKEN));

        assert!(add(&server).await.is_ok_and(|status| status != connected));
        gateway.remove("keyed").unwrap();
        server.headers.clear();
        gateway.put(server.clone(), None).unwrap();
        assert_eq!(gateway.servers(), [server]);
    });
}

#[test]
fn a_typed_server_is_a_name_and_a_url() {
    assert!(McpServer::parse("up", " https://a.test/mcp ").is_ok());
    for (name, url) in [
        ("two words", "https://a.test/mcp"),
        ("cydonia", "https://a.test/mcp"),
        ("", "https://a.test/mcp"),
        ("a", ""),
        ("a", "npx some-server"),
        ("a", "ftp://a.test"),
    ] {
        assert!(McpServer::parse(name, url).is_err(), "{name:?} {url:?}");
    }
}

#[test]
fn headers_leave_this_computer_over_tls_alone() {
    let carried = |url: &str, name: &str| {
        let mut server = McpServer::parse("a", url).unwrap();
        server.headers.insert(name.into(), "secret".into());
        server.carried().is_ok()
    };
    assert!(carried("https://a.test/mcp", "X-Api-Key"));
    assert!(carried("http://127.0.0.1:1/mcp", "X-Api-Key"));
    assert!(carried("http://localhost:1/mcp", "Authorization"));
    assert!(!carried("http://a.test/mcp", "X-Api-Key"));
    assert!(!carried("https://a.test/mcp", "Mcp-Session-Id"));
    assert!(!carried("https://a.test/mcp", "not a name"));
}

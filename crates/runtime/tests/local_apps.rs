//! Apps loaded from a folder, with a `crab` and a local node of the test's
//! own.
#![cfg(unix)]

use artifact::testing::Scratch;
use axum::{
    Json, Router,
    extract::State,
    http::StatusCode,
    routing::{get, post},
};
use cydonia_runtime::{Runtime, agent::acp};
use protocol::{
    app::{Build, Event},
    apps::Handler as _,
};
use serde_json::{Value, json};
use std::{
    collections::VecDeque,
    fs,
    net::Ipv4Addr,
    os::unix::fs::PermissionsExt as _,
    path::{Path, PathBuf},
    time::Duration,
};
use tokio::net::TcpListener;

/// The page the service `tally` serves is its folder's `ui/page.html`, and its
/// digest that file's text in hex.
fn digest(folder: &Path) -> String {
    let page = fs::read(folder.join("ui/page.html")).unwrap();
    page.iter().map(|byte| format!("{byte:02x}")).collect()
}

async fn node(folder: PathBuf) -> String {
    let idl = |State(folder): State<PathBuf>| async move {
        Json(json!({
            "digest": digest(&folder),
            "ui": [{ "name": "page", "csp": { "connect_domains": ["https://a.test"] } }],
            "tools": [
                { "name": "save", "parameters": { "type": "object" }, "public": true },
                { "name": "hidden", "parameters": { "type": "object" } },
                {
                    "name": "show", "parameters": { "type": "object" },
                    "public": true, "query": true, "ui": "page",
                },
            ],
        }))
    };
    let page = |State(folder): State<PathBuf>| async move {
        fs::read_to_string(folder.join("ui/page.html")).unwrap()
    };
    let router = Router::new()
        .route("/services/local/tally/idl", get(idl))
        .route("/services/local/tally/ui/page", get(page))
        .route(
            "/services/local/tally/tools/show",
            post(|| async { Json(json!({ "done": "{\"count\":1}" })) }),
        )
        .route(
            "/services/local/tally/tools/save",
            post(|| async { (StatusCode::BAD_REQUEST, Json(json!({ "error": "full" }))) }),
        )
        .with_state(folder);
    let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).await.unwrap();
    let origin = format!("http://{}", listener.local_addr().unwrap());
    tokio::spawn(async move { axum::serve(listener, router).await });
    origin
}

/// Put a `crab` of `version` first on the `PATH`, whose deploy fails while
/// the folder holds a file named `broken`.
fn install(bin: &Path, version: &str, node: &str) {
    fs::create_dir_all(bin).unwrap();
    let crab = bin.join("crab");
    let script = format!(
        r#"#!/bin/sh
case "$*" in
  --version) echo "crab {version}" ;;
  "--json context ls") echo '[{{"name":"node","host":"{node}"}}]' ;;
  "--context node deploy "*)
    if [ -e "$4/broken" ]; then
      echo "   Compiling tally v0.1.0" >&2
      echo "error: no such thing" >&2
      exit 1
    fi ;;
  *) exit 2 ;;
esac
"#
    );
    fs::write(&crab, script).unwrap();
    fs::set_permissions(&crab, fs::Permissions::from_mode(0o755)).unwrap();
}

/// The runtime's app events, in order.
struct Heard {
    runtime: Runtime,
    held: VecDeque<Event>,
}

impl Heard {
    /// The next event `wanted` answers for, those before it dropped.
    async fn until<T>(&mut self, mut wanted: impl FnMut(Event) -> Option<T>) -> T {
        let wake = self.runtime.waker();
        tokio::time::timeout(Duration::from_secs(20), async {
            loop {
                while let Some(event) = self.held.pop_front() {
                    if let Some(found) = wanted(event) {
                        return found;
                    }
                }
                self.runtime.poll();
                self.held.extend(self.runtime.take().apps);
                if self.held.is_empty() {
                    wake.notified().await;
                }
            }
        })
        .await
        .expect("no such event")
    }

    async fn build(&mut self, wanted: impl Fn(&Build) -> bool) {
        self.until(|event| match event {
            Event::Listed(apps) => {
                let build = &apps.first()?.local.as_ref()?.build;
                wanted(build).then_some(())
            }
            _ => None,
        })
        .await
    }

    async fn open(&mut self, server: &str) -> Result<artifact::session::chat::AppCall, String> {
        self.runtime.open(server.to_owned(), String::new(), 1);
        self.until(|event| match event {
            Event::Opened { call, .. } => Some(call),
            _ => None,
        })
        .await
    }

    async fn page(&mut self, server: &str, uri: &str) -> Result<protocol::app::Page, String> {
        self.runtime
            .page(server.to_owned(), None, uri.to_owned(), 2);
        self.until(|event| match event {
            Event::Page { page, .. } => Some(page),
            _ => None,
        })
        .await
    }

    async fn call(&mut self, server: &str, tool: &str) -> Result<Value, String> {
        let params = json!({ "name": tool }).to_string();
        self.runtime
            .request(server.to_owned(), None, "tools/call".into(), params, 3);
        self.until(|event| match event {
            Event::Answered { answer, .. } => Some(answer),
            _ => None,
        })
        .await
        .map(|answer| serde_json::from_str(&answer).unwrap())
    }
}

#[test]
fn a_loaded_app_is_built_as_it_is_opened_and_again_as_its_files_are_saved() {
    let home = Scratch::config_home("local-apps");
    let folder = home.project("tally");
    fs::create_dir_all(folder.join("ui")).unwrap();
    fs::write(folder.join("ui/page.html"), "<p>one</p>").unwrap();
    let bin = home.path().join("bin");
    let path = format!("{}:{}", bin.display(), std::env::var("PATH").unwrap());
    // SAFETY: nextest runs each test in a process of its own, and no other
    // thread of this one has started.
    unsafe { std::env::set_var("PATH", path) };

    acp::runtime().block_on(async {
        let node = node(folder.clone()).await;
        install(&bin, "0.2.3", &node);
        let mut heard = Heard {
            runtime: Runtime::load(),
            held: VecDeque::new(),
        };
        assert!(heard.runtime.load(folder.clone()).is_err());
        fs::write(
            folder.join("crab.toml"),
            "[image]\nname = \"me/tally:1.0.0\"\n",
        )
        .unwrap();
        let server = heard.runtime.load(folder.clone()).unwrap();
        assert_eq!(heard.runtime.load(folder.clone()), Ok(server.clone()));
        heard.build(|build| *build == Build::Waiting).await;

        // An old `crab` is refused, and a new one taken without a restart.
        assert!(heard.open(&server).await.is_err());
        install(&bin, "0.2.4", &node);
        let opened = heard.open(&server).await.unwrap();
        assert_eq!(opened.tool, "show");
        let result: Value = serde_json::from_str(&opened.result).unwrap();
        assert_eq!(result["structuredContent"], json!({ "count": 1 }));
        let page = heard.page(&server, &opened.page).await.unwrap();
        assert_eq!(page.html, "<p>one</p>");
        assert_eq!(page.reach.connect, ["https://a.test"]);

        // Its page calls its public tools alone, and hears why one failed.
        let refused = heard.call(&server, "save").await.unwrap();
        assert_eq!(refused["isError"], true);
        assert_eq!(refused["content"][0]["text"], "full");
        assert!(heard.call(&server, "hidden").await.is_err());

        fs::write(folder.join("ui/page.html"), "<p>two</p>").unwrap();
        let now = digest(&folder);
        heard
            .build(|build| *build == Build::Ready(now.clone()))
            .await;
        let again = heard.open(&server).await.unwrap();
        assert_ne!(again.page, opened.page);
        let page = heard.page(&server, &again.page).await.unwrap();
        assert_eq!(page.html, "<p>two</p>");

        fs::write(folder.join("broken"), "").unwrap();
        heard
            .build(|build| *build == Build::Failed("error: no such thing".into()))
            .await;
        assert_eq!(
            heard.open(&server).await,
            Err("error: no such thing".into())
        );

        heard.runtime.unload(server.clone()).unwrap();
        assert_eq!(heard.runtime.apps(), []);
        assert!(heard.open(&server).await.is_err());
        assert!(folder.join("crab.toml").exists());
    });
}

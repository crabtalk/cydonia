//! An MCP App's page, live, with the call it shows: a frame its own server's
//! pages alone are in, reaching the origins it declares and nothing of
//! Cydonia's but what [`AppFrame`] answers it.

use crate::{
    model::{host::Host, project::Machine, settings::Paint},
    view::kit::web::console::ConsoleLog,
};
use artifact::session::chat::AppCall;
use bezel::{
    gpui::{
        AnyElement, Bounds, Context, Entity, EventEmitter, Hsla, IntoElement, Pixels, Render,
        SharedString, Subscription, Task, Window, canvas, div, prelude::*, px,
    },
    theme::{ControlSize, Sizing as _, TextStyle, Theme, Typeset as _},
    ui::{
        scroll::{self, Axes},
        widgets::{ButtonStyle, Buttons as _},
    },
};
use browser::{
    ConsoleLevel, ConsoleMessage, DataStore, EvalError, LoadState, Response, WebView, WebViewEvent,
};
use protocol::{
    app::{Event, Page, Reach},
    apps,
    window::Viewed,
};
use serde_json::{Value, json};
use sha2::{Digest as _, Sha256};
use std::{
    cell::Cell,
    path::PathBuf,
    rc::Rc,
    sync::atomic::{AtomicU64, Ordering},
    time::{Duration, Instant},
};

/// The page around an app's, and the script run ahead of the app's own.
const HOST: &str = include_str!("host.html");
const GUEST: &str = include_str!("guest.js");
/// The schemes the two are served on. An app's host is its server's alone.
const HOST_SCHEME: &str = "cydonia-app-host";
const APP_SCHEME: &str = "cydonia-app";
/// The store apps keep their data in, apart from the browser's.
const STORE: [u8; 16] = *b"cydonia-mcp-apps";
const STORE_DIR: &str = "app-pages";

/// The version of MCP Apps spoken here.
const VERSION: &str = "2026-01-26";
/// JSON-RPC's codes for an error of the receiver's own, and for parameters it
/// does not take.
const INTERNAL: i32 = -32603;
const INVALID: i32 = -32602;

/// How long a call into the page is given, and one waiting for what it posts,
/// which the page itself answers empty before that.
const POST: Duration = Duration::from_secs(10);
const TAKE: Duration = Duration::from_secs(30);
/// How long before a page that did not answer is asked again.
const RETRY: Duration = Duration::from_secs(1);
/// The least time between two links a page opens.
const LINK_GAP: Duration = Duration::from_secs(1);

static NEXT_ID: AtomicU64 = AtomicU64::new(1);

/// How tall a page is before it says, and the tallest it is drawn.
const HEIGHT: f32 = 240.;
const HEIGHT_MAX: f32 = 8000.;
/// The most a page may say it shows, in bytes.
const SAYS_MAX: usize = 16 * 1024;
/// How much of a message waiting to be sent shows before it scrolls.
const MESSAGE_MAX: f32 = 160.;
const RADIUS: f32 = 10.;

/// What a page shows, and where its server is.
pub(crate) struct Source {
    pub(crate) machine: Machine,
    /// The project a server that is a command runs in; the home directory
    /// without one.
    pub(crate) project: Option<PathBuf>,
    pub(crate) call: AppCall,
}

/// What a page is laid out in.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Fit {
    /// A column, as tall as the page is, in the session its messages go to.
    Column,
    /// The whole of a pane, which draws the message waiting — see
    /// [`AppFrame::question`].
    Pane,
}

pub(crate) enum FrameEvent {
    /// A wheel over the page that it had no use for: how far down to scroll.
    Scrolled(Pixels),
    /// A message the page wrote and the user agreed to send.
    Said(String),
}

/// Who a page's message goes to.
pub(crate) enum To {
    /// The session it is in.
    Session,
    /// The agent the element picks.
    Agent(AnyElement),
    Nobody,
}

/// A message of the page's waiting for the user, with the request it is to
/// answer.
struct Asked {
    id: Value,
    text: String,
}

pub(crate) struct AppFrame {
    /// What the browser tools name the page by. No two frames are given one.
    pub(crate) id: u64,
    source: Source,
    fit: Fit,
    /// The page once its server sent it, or why it did not.
    page: Option<Result<Page, SharedString>>,
    browser: Option<Entity<WebView>>,
    /// Whether the page has said it is ready for what the host tells it.
    ready: bool,
    height: f32,
    /// Where the page was last drawn.
    bounds: Rc<Cell<Bounds<Pixels>>>,
    /// The context the page was last told.
    told: Value,
    asked: Option<Asked>,
    /// What it last said it shows, for the agent.
    says: Option<String>,
    pub(crate) console: ConsoleLog,
    linked: Option<Instant>,
    _load: Task<()>,
    _posts: Task<()>,
    _browser: Option<Subscription>,
}

impl EventEmitter<FrameEvent> for AppFrame {}

/// `color` as CSS writes it.
fn css(color: Hsla) -> String {
    let rgba = color.to_rgb();
    let channel = |value: f32| (value.clamp(0., 1.) * 255.).round() as u8;
    format!(
        "rgba({}, {}, {}, {:.3})",
        channel(rgba.r),
        channel(rgba.g),
        channel(rgba.b),
        rgba.a
    )
}

/// `text` as a page's attribute may hold it.
fn quoted(text: &str) -> String {
    text.replace('&', "&amp;").replace('"', "&quot;")
}

/// The policy a page reaching `reach` is held to.
fn policy(reach: &Reach) -> String {
    // A source of any other scheme, or one that would end the directive, is
    // left out.
    let listed = |domains: &[String], none: &str| {
        let kept: Vec<_> = domains
            .iter()
            .map(String::as_str)
            .filter(|domain| {
                let plain = !domain.is_empty()
                    && !domain.contains(|c: char| c.is_whitespace() || ";,'\"<>".contains(c));
                let scheme = domain
                    .split_once(':')
                    .map(|(scheme, _)| scheme)
                    .filter(|_| domain.contains("://") || domain.ends_with(':'));
                plain
                    && scheme.is_none_or(|scheme| {
                        ["https", "http", "wss", "ws", "data", "blob"].contains(&scheme)
                    })
            })
            .collect();
        match kept.is_empty() {
            true => none.to_owned(),
            false => kept.join(" "),
        }
    };
    let resource = listed(&reach.resource, "");
    format!(
        "default-src 'none'; script-src 'self' 'unsafe-inline' {resource}; \
         style-src 'self' 'unsafe-inline' {resource}; img-src 'self' data: {resource}; \
         font-src 'self' {resource}; media-src 'self' data: {resource}; connect-src {}; \
         frame-src {}; base-uri {}; object-src 'none'; form-action 'none'",
        listed(&reach.connect, "'none'"),
        listed(&reach.frame, "'none'"),
        listed(&reach.base, "'self'"),
    )
}

/// `page` with its policy and [`GUEST`] ahead of everything it holds but its
/// doctype.
fn guarded(page: &Page) -> String {
    let mut rest = page
        .html
        .trim_start_matches(['\u{feff}', ' ', '\t', '\r', '\n']);
    while let Some(comment) = rest.strip_prefix("<!--") {
        let Some((_, after)) = comment.split_once("-->") else {
            break;
        };
        rest = after.trim_start();
    }
    let doctype = rest
        .get(..9)
        .filter(|start| start.eq_ignore_ascii_case("<!doctype"))
        .and_then(|_| rest.find('>'))
        .map_or(0, |end| end + 1);
    let (doctype, body) = rest.split_at(doctype);
    format!(
        "{doctype}<meta charset=\"utf-8\"><meta http-equiv=\"Content-Security-Policy\" \
         content=\"{}\"><script>{GUEST}</script>{body}",
        quoted(&policy(&page.reach)),
    )
}

/// The text of `content`, a content block or a list of them.
fn written(content: &Value) -> String {
    let parts = content
        .as_array()
        .map_or(std::slice::from_ref(content), Vec::as_slice);
    let text: Vec<_> = parts
        .iter()
        .filter_map(|part| part["text"].as_str())
        .collect();
    text.join("\n\n")
}

/// `scheme://rest` as a page names it: a web view on Windows serves it on
/// `http`.
fn address(scheme: &str, rest: &str) -> String {
    match cfg!(windows) {
        true => format!("http://{scheme}.{rest}"),
        false => format!("{scheme}://{rest}"),
    }
}

impl AppFrame {
    pub(crate) fn new(source: Source, fit: Fit, cx: &mut Context<Self>) -> Self {
        let mut frame = Self {
            id: NEXT_ID.fetch_add(1, Ordering::Relaxed),
            source,
            fit,
            page: None,
            browser: None,
            ready: false,
            height: HEIGHT,
            bounds: Rc::default(),
            told: Value::Null,
            asked: None,
            says: None,
            console: ConsoleLog::default(),
            linked: None,
            _load: Task::ready(()),
            _posts: Task::ready(()),
            _browser: None,
        };
        frame.load(cx);
        frame
    }

    /// Ask the server for the page.
    fn load(&mut self, cx: &mut Context<Self>) {
        self.rest();
        self.page = None;
        self.says = None;
        let source = &self.source;
        let (server, project) = (source.call.server.clone(), source.project.clone());
        let uri = source.call.page.clone();
        let answer = Host::ask(cx, source.machine, move |ticket| apps::Request::page {
            server,
            project,
            uri,
            ticket,
        });
        self._load = cx.spawn(async move |this, cx| {
            let page = match answer.await {
                Ok(Event::Page { page, .. }) => page.map_err(SharedString::from),
                _ => Err("its machine is not connected".into()),
            };
            this.update(cx, |this, cx| {
                this.page = Some(page);
                cx.notify();
            })
            .ok();
        });
        cx.notify();
    }

    /// The page and what it last said it shows, where it said.
    pub(crate) fn viewed(&self) -> Option<Viewed> {
        let call = &self.source.call;
        Some(Viewed {
            server: call.server.clone(),
            title: call.title.clone(),
            says: self.says.clone()?,
        })
    }

    /// The server the page is from, and what the call it shows is titled.
    #[cfg(not(target_os = "linux"))]
    pub(crate) fn named(&self) -> (&str, &str) {
        (&self.source.call.server, &self.source.call.title)
    }

    /// The running page's web view, whose main frame holds the app's page in
    /// a frame of its own: `app.run` there runs an expression in it.
    #[cfg(not(target_os = "linux"))]
    pub(crate) fn webview(&self) -> Option<Entity<WebView>> {
        self.browser.clone()
    }

    /// Whether a message of the page's waits for the user.
    pub(crate) fn asks(&self) -> bool {
        self.asked.is_some()
    }

    /// Whether the page is running.
    pub(crate) fn is_live(&self) -> bool {
        self.browser.is_some()
    }

    /// Let go of the running page, keeping its height. It starts again the
    /// next time it is drawn.
    pub(crate) fn rest(&mut self) {
        self.browser = None;
        self.ready = false;
        self.asked = None;
        self._browser = None;
        self._posts = Task::ready(());
    }

    /// The host an app's address has: one per server and machine, so what a
    /// server's pages store is theirs.
    fn origin(&self) -> String {
        let machine = match self.source.machine {
            Machine::Local => String::new(),
            Machine::Saved(id) => id.to_string(),
        };
        let digest = Sha256::digest(format!("{machine}/{}", self.source.call.server));
        format!("{digest:x}")[..32].to_owned()
    }

    /// Start `page`.
    fn open(&mut self, page: &Page, window: &mut Window, cx: &mut Context<Self>) {
        let origin = self.origin();
        let theme = Theme::of(cx);
        let host = HOST
            .replace("{origin}", &address(APP_SCHEME, &origin))
            .replace("{page}", &address(APP_SCHEME, &format!("{origin}/")))
            .replace("{scheme}", scheme(theme))
            .replace("{background}", &Paint::from_hsla(theme.bg).key());
        let app = guarded(page);
        let app_url = format!("{APP_SCHEME}://{origin}/");
        let host_url = format!("{HOST_SCHEME}://app/");
        let mut store = DataStore::new().with_identifier(STORE);
        if let Ok(dir) = runtime::config::dir() {
            store = store.with_directory(dir.join(STORE_DIR));
        }
        let browser = cx.new(|cx| {
            WebView::new(host_url.clone(), window, cx)
                .with_scheme(HOST_SCHEME)
                .with_scheme(APP_SCHEME)
                .with_data_store(store)
        });
        self._browser = Some(cx.subscribe_in(
            &browser,
            window,
            move |this, _, event: &WebViewEvent, window, cx| match event {
                WebViewEvent::Request(request) => {
                    let body = match &request.url {
                        url if *url == host_url => &host,
                        url if *url == app_url => &app,
                        _ => return request.respond(Response::status(404)),
                    };
                    request.respond(Response {
                        status: 200,
                        content_type: Some("text/html; charset=utf-8".to_owned()),
                        body: body.clone().into_bytes(),
                    });
                }
                WebViewEvent::Load(LoadState::Finished) => this.listen(window, cx),
                WebViewEvent::Error(error) => {
                    this.rest();
                    this.page = Some(Err(error.clone().into()));
                    cx.notify();
                }
                _ => {}
            },
        ));
        self.browser = Some(browser);
    }

    /// Answer what the page posts, for as long as it runs.
    fn listen(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self._posts = cx.spawn_in(window, async move |this, cx| {
            loop {
                let take = this.update(cx, |this, cx| {
                    let browser = this.browser.as_ref()?.read(cx);
                    Some(browser.eval_async::<Vec<String>>("app.take()", TAKE, cx))
                });
                let Ok(Some(take)) = take else { return };
                match take.await {
                    Ok(posts) => {
                        for post in posts {
                            let Ok(message) = serde_json::from_str::<Value>(&post) else {
                                continue;
                            };
                            let heard = this
                                .update_in(cx, |this, window, cx| this.hear(message, window, cx));
                            if heard.is_err() {
                                return;
                            }
                        }
                    }
                    Err(EvalError::Timeout) => {}
                    Err(_) => cx.background_executor().timer(RETRY).await,
                }
            }
        });
    }

    /// Hand `message` to the page.
    fn post(&self, message: Value, cx: &Context<Self>) {
        self.run(&format!("app.post({message})"), cx);
    }

    fn run(&self, script: &str, cx: &Context<Self>) {
        if let Some(browser) = &self.browser {
            browser.read(cx).eval::<Value>(script, POST, cx).detach();
        }
    }

    fn notify_page(&self, method: &str, params: Value, cx: &Context<Self>) {
        self.post(
            json!({ "jsonrpc": "2.0", "method": method, "params": params }),
            cx,
        );
    }

    /// Answer the page's request `id`.
    fn answer(&self, id: Value, answer: Result<Value, Value>, cx: &Context<Self>) {
        let (key, answer) = match answer {
            Ok(result) => ("result", result),
            Err(error) => ("error", error),
        };
        self.post(json!({ "jsonrpc": "2.0", "id": id, key: answer }), cx);
    }

    /// Take one message of the page's.
    fn hear(&mut self, mut message: Value, window: &mut Window, cx: &mut Context<Self>) {
        let id = message.get("id").filter(|id| !id.is_null()).cloned();
        let Some(method) = message["method"].as_str().map(str::to_owned) else {
            return;
        };
        let params = message["params"].take();
        match (method.as_str(), id) {
            ("ui/initialize", Some(id)) => {
                self.told = self.context(cx);
                let capabilities = json!({
                    "openLinks": {}, "serverTools": {}, "serverResources": {}, "logging": {},
                    "message": { "text": {} },
                    "updateModelContext": { "text": {}, "structuredContent": {} },
                });
                let answer = json!({
                    "protocolVersion": VERSION,
                    "hostInfo": { "name": "Cydonia", "version": env!("CARGO_PKG_VERSION") },
                    "hostCapabilities": capabilities,
                    "hostContext": self.told,
                });
                self.answer(id, Ok(answer), cx);
            }
            ("ui/notifications/initialized", _) => {
                self.ready = true;
                let read = |text: &str| serde_json::from_str::<Value>(text).unwrap_or_default();
                let call = &self.source.call;
                let (input, result) = (read(&call.input), read(&call.result));
                self.notify_page(
                    "ui/notifications/tool-input",
                    json!({ "arguments": input }),
                    cx,
                );
                self.notify_page("ui/notifications/tool-result", result, cx);
            }
            ("ui/notifications/size-changed", _) => {
                let height = params["height"].as_f64().map(|height| height as f32);
                if let Some(height) = height.filter(|height| height.is_finite() && *height > 0.) {
                    let height = height.ceil().min(HEIGHT_MAX);
                    if height != self.height {
                        self.height = height;
                        cx.notify();
                    }
                }
            }
            ("cydonia/wheel", None) => {
                if let Some(by) = params["y"].as_f64() {
                    cx.emit(FrameEvent::Scrolled(px(by as f32)));
                }
            }
            ("cydonia/console", None) => {
                let level = match params["level"].as_str() {
                    Some("debug") => ConsoleLevel::Debug,
                    Some("info") => ConsoleLevel::Info,
                    Some("warn") => ConsoleLevel::Warn,
                    Some("error") => ConsoleLevel::Error,
                    _ => ConsoleLevel::Log,
                };
                self.console.push(ConsoleMessage {
                    level,
                    text: params["text"].as_str().unwrap_or_default().to_owned(),
                    source: self.source.call.page.clone(),
                });
            }
            ("cydonia/link", None) => {
                self.follow(&params, window, cx);
            }
            ("ui/open-link", Some(id)) => {
                let result = match self.follow(&params, window, cx) {
                    true => json!({}),
                    false => json!({ "isError": true }),
                };
                self.answer(id, Ok(result), cx);
            }
            ("ui/message", Some(id)) => {
                let text = written(&params["content"]);
                if text.trim().is_empty() || self.asked.is_some() {
                    return self.answer(id, Ok(json!({ "isError": true })), cx);
                }
                self.asked = Some(Asked { id, text });
                cx.notify();
            }
            ("ui/update-model-context", Some(id)) => {
                let mut says = written(&params["content"]);
                let held = &params["structuredContent"];
                if held.as_object().is_some_and(|held| !held.is_empty()) {
                    if !says.is_empty() {
                        says.push_str("\n\n");
                    }
                    says.push_str(&held.to_string());
                }
                if says.len() > SAYS_MAX {
                    let message = format!("the context is over {SAYS_MAX} bytes");
                    let error = json!({ "code": INVALID, "message": message });
                    return self.answer(id, Err(error), cx);
                }
                self.says = (!says.trim().is_empty()).then_some(says);
                self.answer(id, Ok(json!({})), cx);
            }
            ("ui/request-display-mode", Some(id)) => {
                self.answer(id, Ok(json!({ "mode": self.mode() })), cx);
            }
            (_, Some(id)) => self.pass(id, method, params, cx),
            _ => {}
        }
    }

    /// Pass a request to the page's server, which answers it.
    fn pass(&mut self, id: Value, method: String, params: Value, cx: &mut Context<Self>) {
        let source = &self.source;
        let (server, project) = (source.call.server.clone(), source.project.clone());
        let answer = Host::ask(cx, source.machine, move |ticket| apps::Request::request {
            server,
            project,
            method,
            params: params.to_string(),
            ticket,
        });
        // The page that asked. One started since numbers its requests anew.
        let asker = self.browser.as_ref().map(Entity::downgrade);
        cx.spawn(async move |this, cx| {
            let lost = || json!({ "code": INTERNAL, "message": "the server is not reachable" });
            let read = |text: String| serde_json::from_str::<Value>(&text);
            let answer = match answer.await {
                Ok(Event::Answered {
                    answer: Ok(result), ..
                }) => read(result).map_err(|_| lost()),
                Ok(Event::Answered {
                    answer: Err(error), ..
                }) => Err(read(error).unwrap_or_else(|_| lost())),
                _ => Err(lost()),
            };
            this.update(cx, |this, cx| {
                if this.browser.as_ref().map(Entity::downgrade) == asker {
                    this.answer(id, answer, cx);
                }
            })
            .ok();
        })
        .detach();
    }

    /// Open the link `params` names in the browser. Refused unless the pointer
    /// is over the page in the window in front, and for one right after
    /// another.
    fn follow(&mut self, params: &Value, window: &Window, cx: &mut Context<Self>) -> bool {
        let url = params["url"]
            .as_str()
            .and_then(|url| url::Url::parse(url).ok());
        let Some(url) = url.filter(|url| ["https", "http", "mailto"].contains(&url.scheme()))
        else {
            return false;
        };
        let over = self.bounds.get().contains(&window.mouse_position());
        if !over
            || !window.is_window_active()
            || self.linked.is_some_and(|last| last.elapsed() < LINK_GAP)
        {
            return false;
        }
        self.linked = Some(Instant::now());
        cx.open_url(url.as_str());
        true
    }

    /// Answer the message waiting, sending it where `send`.
    fn settle(&mut self, send: bool, cx: &mut Context<Self>) {
        let Some(Asked { id, text }) = self.asked.take() else {
            return;
        };
        let result = match send {
            true => json!({}),
            false => json!({ "isError": true }),
        };
        self.answer(id, Ok(result), cx);
        if send {
            cx.emit(FrameEvent::Said(text));
        }
        cx.notify();
    }

    /// What MCP Apps calls the way the page is drawn.
    fn mode(&self) -> &'static str {
        match self.fit {
            Fit::Column => "inline",
            Fit::Pane => "fullscreen",
        }
    }

    /// What the page is told of where it is drawn.
    fn context(&self, cx: &Context<Self>) -> Value {
        let theme = Theme::of(cx);
        let size = self.bounds.get().size;
        let mut context = json!({
            "theme": scheme(theme),
            "displayMode": self.mode(),
            "availableDisplayModes": [self.mode()],
            "platform": "desktop",
            "styles": { "variables": {
                "--color-background-primary": css(theme.bg),
                "--color-background-secondary": css(theme.surface),
                "--color-background-tertiary": css(theme.surface_raised),
                "--color-background-inverse": css(theme.solid),
                "--color-background-danger": css(theme.danger_muted),
                "--color-background-success": css(theme.success_muted),
                "--color-background-warning": css(theme.warning_muted),
                "--color-text-primary": css(theme.text),
                "--color-text-secondary": css(theme.text_muted),
                "--color-text-tertiary": css(theme.text_faint),
                "--color-text-inverse": css(theme.on_solid),
                "--color-text-danger": css(theme.danger),
                "--color-text-success": css(theme.success),
                "--color-text-warning": css(theme.warning),
                "--color-text-disabled": css(theme.text_faint),
                "--color-border-primary": css(theme.border),
                "--color-border-secondary": css(theme.border_faint),
                "--color-border-tertiary": css(theme.border_strong),
                "--color-border-danger": css(theme.danger),
                "--color-border-success": css(theme.success),
                "--color-border-warning": css(theme.warning),
                "--color-ring-primary": css(theme.ring),
                "--font-sans": "system-ui, sans-serif",
                "--font-mono": format!("\"{}\", ui-monospace, monospace", theme.font_mono),
                "--font-text-xs-size": format!("{}px", TextStyle::Caption.painted()),
                "--font-text-sm-size": format!("{}px", TextStyle::Callout.painted()),
                "--font-text-md-size": format!("{}px", TextStyle::Body.painted()),
                "--border-width-regular": "1px",
            } },
        });
        if size.width > px(0.) {
            context["containerDimensions"] = match self.fit {
                Fit::Column => json!({ "width": f32::from(size.width).round() }),
                Fit::Pane => json!({
                    "width": f32::from(size.width).round(),
                    "height": f32::from(size.height).round(),
                }),
            };
        }
        context
    }

    /// Tell a running page what changed of where it is drawn.
    fn tell(&mut self, cx: &mut Context<Self>) {
        if !self.ready {
            return;
        }
        let context = self.context(cx);
        if context == self.told {
            return;
        }
        let changed: serde_json::Map<_, _> = context
            .as_object()
            .into_iter()
            .flatten()
            .filter(|(key, value)| self.told.get(key) != Some(value))
            .map(|(key, value)| (key.clone(), value.clone()))
            .collect();
        self.told = context;
        let theme = Theme::of(cx);
        self.run(
            &format!(
                "app.paint({}, {})",
                json!(scheme(theme)),
                json!(Paint::from_hsla(theme.bg).key())
            ),
            cx,
        );
        self.notify_page(
            "ui/notifications/host-context-changed",
            Value::Object(changed),
            cx,
        );
    }

    /// The message waiting, who it goes to, and the two answers to it.
    pub(crate) fn question(&self, to: To, cx: &Context<Self>) -> Option<AnyElement> {
        let asked = self.asked.as_ref()?;
        let theme = Theme::of(cx);
        let server = &self.source.call.server;
        let (said, picker) = match to {
            To::Session => (true, None),
            To::Agent(picker) => (true, Some(picker)),
            To::Nobody => (false, None),
        };
        let question = div()
            .p(px(12.))
            .flex()
            .flex_col()
            .gap(px(8.))
            .border_t_1()
            .border_color(theme.border)
            .child(
                div()
                    .text_style(TextStyle::Caption)
                    .text_color(theme.text_muted)
                    .child(match said {
                        true => format!("{server} wants to send this as your message"),
                        false => format!("{server} wants to send this, and you have no agent"),
                    }),
            )
            .child(
                scroll::pane("app-message", Axes::Vertical)
                    .max_h(px(MESSAGE_MAX))
                    .text_style(TextStyle::Body)
                    .text_color(theme.text)
                    .child(asked.text.clone()),
            )
            .child(
                div()
                    .flex()
                    .justify_end()
                    .gap(px(8.))
                    .children(picker)
                    .child(
                        theme
                            .button("Dismiss", ButtonStyle::Secondary, None)
                            .control_size(ControlSize::Small)
                            .id("dismiss-app-message")
                            .on_click(cx.listener(|this, _, _, cx| this.settle(false, cx))),
                    )
                    .children(said.then(|| {
                        theme
                            .button("Send", ButtonStyle::Prominent, None)
                            .control_size(ControlSize::Small)
                            .id("send-app-message")
                            .on_click(cx.listener(|this, _, _, cx| this.settle(true, cx)))
                    })),
            );
        Some(question.into_any_element())
    }
}

/// CSS's name for the appearance `theme` is.
fn scheme(theme: &Theme) -> &'static str {
    match theme.appearance.is_dark() {
        true => "dark",
        false => "light",
    }
}

impl Render for AppFrame {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if self.browser.is_none()
            && let Some(Ok(page)) = self.page.clone()
        {
            self.open(&page, window, cx);
        }
        self.tell(cx);
        let theme = Theme::of(cx).clone();
        let column = self.fit == Fit::Column;
        let border = column
            && !matches!(
                &self.page,
                Some(Ok(Page {
                    border: Some(false),
                    ..
                }))
            );
        let failed = match &self.page {
            Some(Err(why)) => Some(why.clone()),
            _ => None,
        };
        if let Some(why) = failed {
            return div()
                .when(!column, |line| line.p(px(20.)))
                .flex()
                .items_center()
                .gap(px(12.))
                .text_style(TextStyle::Caption)
                .text_color(theme.text_muted)
                .child(div().flex_1().min_w_0().child(format!(
                    "The page of {} did not load: {why}",
                    self.source.call.title
                )))
                .child(
                    theme
                        .button("Try again", ButtonStyle::Secondary, None)
                        .control_size(ControlSize::Small)
                        .id("reload-app")
                        .flex_none()
                        .on_click(cx.listener(|this, _, _, cx| this.load(cx))),
                )
                .into_any_element();
        }
        let drawn = self.bounds.clone();
        let this = cx.entity().downgrade();
        div()
            .w_full()
            .overflow_hidden()
            .when(column, |frame| frame.rounded(px(RADIUS)))
            .when(!column, |frame| frame.h_full())
            .when(border, |frame| frame.border_1().border_color(theme.border))
            .child(
                div()
                    .relative()
                    .w_full()
                    .map(|page| match column {
                        true => page.h(px(self.height)),
                        false => page.h_full(),
                    })
                    .children(self.browser.clone())
                    .child(
                        canvas(
                            move |bounds, window, _| {
                                let last = drawn.replace(bounds);
                                if last.size != bounds.size {
                                    window.on_next_frame(move |_, cx| {
                                        this.update(cx, |_, cx| cx.notify()).ok();
                                    });
                                }
                            },
                            |_, _, _, _| {},
                        )
                        .absolute()
                        .inset_0(),
                    ),
            )
            .children(column.then(|| self.question(To::Session, cx)).flatten())
            .into_any_element()
    }
}

#[cfg(test)]
#[path = "../../../../../tests/unit/app_page.rs"]
mod tests;

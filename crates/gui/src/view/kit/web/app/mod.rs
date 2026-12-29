//! An MCP App's page, live, with the call it shows: a frame its own server's
//! pages alone are in, reaching the origins it declares and nothing of
//! Cydonia's but what [`AppFrame`] answers it.

use crate::{
    model::{
        host::Host,
        pages::{Address, Pages},
        project::Machine,
        settings::Paint,
    },
    view::{
        kit::{
            text,
            web::{
                self,
                console::ConsoleLog,
                running::{Running, Runs, Shown},
                stills::{Key, Still, Stills},
            },
        },
        window::menubar,
    },
};
use artifact::session::chat::{AppCall, AppData};
use base64::{Engine as _, prelude::BASE64_STANDARD};
use bezel::{
    gpui::{
        AnyElement, AsyncWindowContext, Bounds, Context, Entity, EventEmitter, Hsla, IntoElement,
        Pixels, Render, SharedString, Subscription, Task, WeakEntity, Window, canvas, div, img,
        prelude::*, px,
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
use percent_encoding::percent_decode_str;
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

/// What the methods of [`GUEST`]'s own messages begin with.
const OWN: &str = "cydonia/";

/// The version of MCP Apps spoken here.
const VERSION: &str = "2026-01-26";
/// JSON-RPC's codes for an error of the receiver's own, and for parameters it
/// does not take.
const INTERNAL: i32 = -32603;
const INVALID: i32 = -32602;
/// The code of a file that was not saved.
const REFUSED: i32 = -32000;

/// How long a call into the page is given, and one waiting for what it posts,
/// which the page itself answers empty before that.
const POST: Duration = Duration::from_secs(10);
const TAKE: Duration = Duration::from_secs(30);
/// How long before a page that did not answer is asked again.
const RETRY: Duration = Duration::from_secs(1);
/// How long after a page changes its picture is taken, and the least time
/// between two of them.
const QUIET: Duration = Duration::from_secs(1);
const STILL_GAP: Duration = Duration::from_secs(5);
/// The least time between two links a page opens.
const LINK_GAP: Duration = Duration::from_secs(1);

static NEXT_ID: AtomicU64 = AtomicU64::new(1);

/// How tall a page is before it says, and the tallest it is drawn.
const HEIGHT: f32 = 240.;
const HEIGHT_MAX: f32 = 8000.;
/// The most a page may say it shows, in bytes.
const SAYS_MAX: usize = 16 * 1024;
/// The largest state a page may save, in bytes.
const PLACE_MAX: usize = 64 * 1024;
/// How much of a message waiting to be sent shows before it scrolls.
const MESSAGE_MAX: f32 = 160.;
const RADIUS: f32 = 10.;

/// What a page shows, and where its server is.
pub(crate) struct Source {
    pub(crate) machine: Machine,
    /// The session the call is in, by the runtime's id; none for a tab's.
    pub(crate) session: Option<u64>,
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
    /// A message of the page's waits for the user.
    Asked,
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

/// A state the page asked to have saved, with the requests to answer once it
/// is, each with the page that made it.
struct Save {
    state: Option<String>,
    asked: Vec<(Option<WeakEntity<WebView>>, Value)>,
}

/// A file a page hands over.
enum File {
    Held {
        name: String,
        bytes: Vec<u8>,
    },
    /// One its server holds, to be read there.
    Kept {
        name: String,
        uri: String,
    },
    /// One on the web.
    Linked(String),
}

/// A message of the page's waiting for the user, with the request it is to
/// answer.
struct Asked {
    id: Value,
    text: String,
}

/// What a page is started from.
struct Loaded {
    page: Rc<Page>,
    data: AppData,
}

pub(crate) struct AppFrame {
    /// What the browser tools name the page by. No two frames are given one.
    pub(crate) id: u64,
    source: Source,
    fit: Fit,
    /// What the page is started from, or why it did not come. Dropped with the
    /// running page.
    loaded: Option<Result<Loaded, SharedString>>,
    loading: bool,
    /// Whether the page is to have a border, as it last said.
    border: bool,
    /// Lives for as long as the page is painted, and tells when it is not.
    shown: Shown,
    browser: Option<Entity<WebView>>,
    /// Whether the page has said it is ready for what the host tells it.
    ready: bool,
    height: f32,
    /// The page's last picture, over it until it is ready.
    still: Option<Still>,
    /// The height the page asked for under its picture.
    asked_height: Option<f32>,
    /// Whether a picture is to be taken, and when the last one was.
    taking: bool,
    taken: Option<Instant>,
    /// Where the page was last drawn.
    bounds: Rc<Cell<Bounds<Pixels>>>,
    /// The context the page was last told.
    told: Value,
    asked: Option<Asked>,
    /// What it last said it shows, for the agent.
    says: Option<String>,
    pub(crate) console: ConsoleLog,
    /// Whether the page was told what it last saved, and so may save.
    places: bool,
    /// Whether a save is being made.
    saving: bool,
    /// The save to make after it.
    unsaved: Option<Save>,
    /// Whether the user is being asked where a file of the page's goes.
    exporting: bool,
    linked: Option<Instant>,
    _load: Task<()>,
    _posts: Task<()>,
    /// Takes the picture off the page.
    _uncover: Task<()>,
    _browser: Option<Subscription>,
}

impl EventEmitter<FrameEvent> for AppFrame {}

impl Runs for AppFrame {
    fn shown(&mut self) -> &mut Shown {
        &mut self.shown
    }

    fn running(&self) -> usize {
        self.is_live() as usize
    }

    fn may_rest(&self) -> bool {
        !self.shown.is_some() && !self.asks()
    }

    /// Let go of the running page, keeping its height. It starts again the
    /// next time it is drawn.
    fn rest(&mut self) {
        self.loaded = None;
        self.browser = None;
        self.ready = false;
        self.places = false;
        self.asked = None;
        self.still = None;
        self.asked_height = None;
        self._browser = None;
        self._posts = Task::ready(());
        self._uncover = Task::ready(());
    }
}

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

impl File {
    /// The file a content block holds or links to.
    fn read(content: &Value) -> Option<Self> {
        match content["type"].as_str()? {
            "resource" => {
                let resource = &content["resource"];
                Some(Self::Held {
                    name: Self::name(resource["uri"].as_str()?),
                    bytes: Self::bytes(resource)?,
                })
            }
            "resource_link" => {
                let uri = content["uri"].as_str()?;
                Some(match uri.split_once(':')?.0 {
                    "http" | "https" => Self::Linked(uri.to_owned()),
                    _ => Self::Kept {
                        name: Self::name(uri),
                        uri: uri.to_owned(),
                    },
                })
            }
            _ => None,
        }
    }

    fn bytes(resource: &Value) -> Option<Vec<u8>> {
        match resource["text"].as_str() {
            Some(text) => Some(text.as_bytes().to_vec()),
            None => BASE64_STANDARD.decode(resource["blob"].as_str()?).ok(),
        }
    }

    /// The name `uri` ends in, as a file may have it.
    fn name(uri: &str) -> String {
        let path = uri.split_once("://").map_or(uri, |(_, path)| path);
        let path = path.split(['?', '#']).next().unwrap_or_default();
        let last = path.trim_end_matches('/').rsplit('/').next();
        let last = percent_decode_str(last.unwrap_or_default()).decode_utf8_lossy();
        let name: String = text::file_name(&last)
            .chars()
            .filter(|c| !c.is_control())
            .collect();
        match name.trim_start_matches('.').trim() {
            "" => "download".to_owned(),
            name => name.to_owned(),
        }
    }
}

impl AppFrame {
    pub(crate) fn new(source: Source, fit: Fit, cx: &mut Context<Self>) -> Self {
        let mut frame = Self {
            id: NEXT_ID.fetch_add(1, Ordering::Relaxed),
            source,
            fit,
            loaded: None,
            loading: false,
            border: true,
            shown: Shown::default(),
            browser: None,
            ready: false,
            height: HEIGHT,
            still: None,
            asked_height: None,
            taking: false,
            taken: None,
            bounds: Rc::default(),
            told: Value::Null,
            asked: None,
            says: None,
            console: ConsoleLog::default(),
            places: false,
            saving: false,
            unsaved: None,
            exporting: false,
            linked: None,
            _load: Task::ready(()),
            _posts: Task::ready(()),
            _uncover: Task::ready(()),
            _browser: None,
        };
        frame.load(cx);
        frame
    }

    /// Ask for the page, and for what its call answered.
    fn load(&mut self, cx: &mut Context<Self>) {
        self.loaded = None;
        self.loading = true;
        self.cover(cx);
        let source = &self.source;
        let (machine, call) = (source.machine, &source.call);
        let page = Pages::read(
            Address {
                machine,
                server: call.server.clone(),
                project: source.project.clone(),
                uri: call.page.clone(),
            },
            cx,
        );
        let held = call.data.clone();
        let asked = source.session.filter(|_| held.is_none()).map(|session| {
            let call = call.id.clone();
            Host::ask(cx, machine, move |ticket| apps::Request::data {
                session,
                call,
                ticket,
            })
        });
        self._load = cx.spawn(async move |this, cx| {
            let data = match (held, asked) {
                (Some(data), _) => Ok(data),
                (None, Some(asked)) => match asked.await {
                    Ok(Event::Data { data, .. }) => data.map_err(SharedString::from),
                    _ => Err("its machine is not connected".into()),
                },
                (None, None) => Err("what its tool answered was not kept".into()),
            };
            let page = page.await;
            let loaded = data.and_then(|data| Ok(Loaded { page: page?, data }));
            this.update(cx, |this, cx| {
                this.loading = false;
                if let Ok(loaded) = &loaded {
                    this.border = loaded.page.border != Some(false);
                }
                this.loaded = Some(loaded);
                cx.notify();
            })
            .ok();
        });
    }

    /// What the page's picture is held by; none for a call kept without an id.
    fn key(&self) -> Option<Key> {
        let call = &self.source.call.id;
        (!call.is_empty()).then(|| Key {
            machine: self.source.machine,
            call: call.clone(),
        })
    }

    /// Put the page's last picture over it, and give it that picture's height.
    fn cover(&mut self, cx: &mut Context<Self>) {
        let dark = Theme::of(cx).appearance.is_dark();
        self.still = self
            .key()
            .and_then(|key| Stills::of(&key, cx))
            .filter(|still| still.dark == dark);
        if let Some(still) = &self.still {
            self.height = f32::from(still.size.height);
        }
    }

    /// Show the page itself, as tall as it asked to be under its picture.
    fn uncover(&mut self, cx: &mut Context<Self>) {
        self.still = None;
        if let Some(height) = self.asked_height.take() {
            self.height = height;
        }
        self.changed(cx);
        cx.notify();
    }

    /// Uncover the page once it has drawn what it was told.
    fn settle_in(&mut self, cx: &mut Context<Self>) {
        let Some(browser) = &self.browser else { return };
        let drawn = format!(
            "app.run({})",
            json!(format!(
                "new Promise((drawn) => requestAnimationFrame(() => \
                 requestAnimationFrame(drawn))).then(() => {})",
                web::PAINTED
            ))
        );
        let drawn = browser.read(cx).eval_async::<Value>(&drawn, web::EVAL, cx);
        self._uncover = cx.spawn(async move |this, cx| {
            // A page whose policy runs no script is shown as it is.
            let _ = drawn.await;
            this.update(cx, |this, cx| this.uncover(cx)).ok();
        });
    }

    /// Have the page's picture taken again, once it has drawn what changed.
    fn changed(&mut self, cx: &mut Context<Self>) {
        if self.taking || !self.ready || self.still.is_some() {
            return;
        }
        let Some(key) = self.key() else { return };
        self.taking = true;
        let wait = self.taken.map_or(QUIET, |taken| {
            STILL_GAP.saturating_sub(taken.elapsed()).max(QUIET)
        });
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(wait).await;
            let taken = this.update(cx, |this, cx| {
                this.taking = false;
                let shown = this.shown.is_some() && this.still.is_none();
                let browser = this.browser.as_ref().filter(|_| shown && this.ready)?;
                this.taken = Some(Instant::now());
                let size = this.bounds.get().size;
                let dark = Theme::of(cx).appearance.is_dark();
                Some((browser.read(cx).snapshot(cx), size, dark))
            });
            let Ok(Some((image, size, dark))) = taken else {
                return;
            };
            if let Ok(image) = image.await {
                cx.update(|cx| Stills::keep(key, Still { image, size, dark }, cx));
            }
        })
        .detach();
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
                    this.loaded = Some(Err(error.clone().into()));
                    cx.notify();
                }
                _ => {}
            },
        ));
        self.browser = Some(browser);
        // One that never says it is ready is shown all the same.
        self._uncover = cx.spawn(async move |this, cx| {
            cx.background_executor().timer(web::WAIT).await;
            this.update(cx, |this, cx| this.uncover(cx)).ok();
        });
        Running::note(cx.weak_entity(), cx);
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
        let mut params = message["params"].take();
        // What a page started again draws follows from what it asks its host.
        if !method.starts_with(OWN) {
            self.changed(cx);
        }
        match (method.as_str(), id) {
            ("ui/initialize", Some(id)) => self.greet(id, cx),
            ("ui/set-view-state", Some(id)) => self.place(id, params["state"].take(), cx),
            ("ui/download-file", Some(id)) => self.export(id, &params, window, cx),
            ("ui/notifications/initialized", _) => {
                self.ready = true;
                let read = |text: &str| serde_json::from_str::<Value>(text).unwrap_or_default();
                let Some(Ok(Loaded { data, .. })) = &self.loaded else {
                    return;
                };
                let (input, result) = (read(&data.input), read(&data.result));
                self.notify_page(
                    "ui/notifications/tool-input",
                    json!({ "arguments": input }),
                    cx,
                );
                self.notify_page("ui/notifications/tool-result", result, cx);
                self.settle_in(cx);
            }
            ("ui/notifications/size-changed", _) => {
                let height = params["height"].as_f64().map(|height| height as f32);
                if let Some(height) = height.filter(|height| height.is_finite() && *height > 0.) {
                    let height = height.ceil().min(HEIGHT_MAX);
                    if self.still.is_some() {
                        self.asked_height = Some(height);
                    } else if height != self.height {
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
                cx.emit(FrameEvent::Asked);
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

    /// Answer the page's `ui/initialize`, with what it saved the last time.
    fn greet(&mut self, id: Value, cx: &mut Context<Self>) {
        let source = &self.source;
        let (session, server) = (source.session, source.call.server.clone());
        let call = source.call.id.clone();
        let answer = Host::ask(cx, source.machine, move |ticket| apps::Request::placed {
            session,
            server,
            call,
            ticket,
        });
        let asker = self.asker();
        cx.spawn(async move |this, cx| {
            let place = match answer.await {
                Ok(Event::Placed {
                    state: Ok(state), ..
                }) => state.map_or(Some(Value::Null), |state| serde_json::from_str(&state).ok()),
                _ => None,
            };
            this.update(cx, |this, cx| {
                if this.asker() != asker {
                    return;
                }
                this.places = place.is_some();
                this.told = this.context(cx);
                let mut context = this.told.clone();
                let mut capabilities = json!({
                    "openLinks": {}, "serverTools": {}, "serverResources": {}, "logging": {},
                    "downloadFile": {},
                    "message": { "text": {} },
                    "updateModelContext": { "text": {}, "structuredContent": {} },
                });
                if let Some(place) = place {
                    context["viewState"] = place;
                    capabilities["viewState"] = json!({ "maxBytes": PLACE_MAX });
                }
                let answer = json!({
                    "protocolVersion": VERSION,
                    "hostInfo": { "name": "Cydonia", "version": env!("CARGO_PKG_VERSION") },
                    "hostCapabilities": capabilities,
                    "hostContext": context,
                });
                this.answer(id, Ok(answer), cx);
            })
            .ok();
        })
        .detach();
    }

    /// The page running, which a request of it is answered to alone: one
    /// started since numbers its requests anew.
    fn asker(&self) -> Option<WeakEntity<WebView>> {
        self.browser.as_ref().map(Entity::downgrade)
    }

    /// Have `state` saved for the page, once any save being made is.
    fn place(&mut self, id: Value, state: Value, cx: &mut Context<Self>) {
        let refused = match &state {
            _ if !self.places => Some("this page's state cannot be saved".to_owned()),
            Value::Null => None,
            Value::Object(_) if state.to_string().len() <= PLACE_MAX => None,
            Value::Object(_) => Some(format!("the state is over {PLACE_MAX} bytes")),
            _ => Some("the state is not an object".to_owned()),
        };
        if let Some(message) = refused {
            let error = json!({ "code": INVALID, "message": message });
            return self.answer(id, Err(error), cx);
        }
        let mut asked = self.unsaved.take().map_or(Vec::new(), |save| save.asked);
        asked.push((self.asker(), id));
        let state = (!state.is_null()).then(|| state.to_string());
        self.unsaved = Some(Save { state, asked });
        if !self.saving {
            self.save(cx);
        }
    }

    /// Make the save waiting, and any asked for while it is made.
    fn save(&mut self, cx: &mut Context<Self>) {
        let Some(Save { state, asked }) = self.unsaved.take() else {
            return;
        };
        self.saving = true;
        let source = &self.source;
        let (session, server) = (source.session, source.call.server.clone());
        let call = source.call.id.clone();
        let answer = Host::ask(cx, source.machine, move |ticket| {
            apps::Request::save_place {
                session,
                server,
                call,
                state,
                ticket,
            }
        });
        cx.spawn(async move |this, cx| {
            let saved = match answer.await {
                Ok(Event::PlaceSaved { saved, .. }) => saved,
                _ => Err("its machine is not connected".to_owned()),
            };
            this.update(cx, |this, cx| {
                let running = this.asker();
                for (asker, id) in asked {
                    if asker == running {
                        let answer = match &saved {
                            Ok(()) => Ok(json!({})),
                            Err(why) => Err(json!({ "code": INTERNAL, "message": why })),
                        };
                        this.answer(id, answer, cx);
                    }
                }
                this.saving = false;
                this.save(cx);
            })
            .ok();
        })
        .detach();
    }

    /// Whether the user is at the page: the pointer over it, in the window in
    /// front.
    fn attended(&self, window: &Window) -> bool {
        self.bounds.get().contains(&window.mouse_position()) && window.is_window_active()
    }

    /// Ask the user where each file `params` holds goes, and write it there. A
    /// link to the web opens in the browser. Refused unless the user is at the
    /// page, and for one while another is asked about.
    fn export(&mut self, id: Value, params: &Value, window: &mut Window, cx: &mut Context<Self>) {
        let refuse = |code: i32, message: &str| Err(json!({ "code": code, "message": message }));
        let files: Option<Vec<_>> = params["contents"]
            .as_array()
            .filter(|contents| !contents.is_empty())
            .and_then(|contents| contents.iter().map(File::read).collect());
        let Some(files) = files else {
            return self.answer(id, refuse(INVALID, "there is no file in it"), cx);
        };
        if self.exporting || !self.attended(window) {
            let message = "the user did not ask for a file";
            return self.answer(id, refuse(REFUSED, message), cx);
        }
        self.exporting = true;
        let asker = self.asker();
        cx.spawn_in(window, async move |this, cx| {
            let mut came = Ok(json!({}));
            for file in files {
                if let Err(why) = Self::write(&this, file, cx).await {
                    came = refuse(REFUSED, &why);
                    break;
                }
            }
            this.update(cx, |this, cx| {
                this.exporting = false;
                if this.asker() == asker {
                    this.answer(id, came, cx);
                }
            })
            .ok();
        })
        .detach();
    }

    /// Put `file` where the user picks.
    async fn write(
        this: &WeakEntity<Self>,
        file: File,
        cx: &mut AsyncWindowContext,
    ) -> Result<(), String> {
        let gone = |_| "the page is closed".to_owned();
        let (name, bytes) = match file {
            File::Held { name, bytes } => (name, bytes),
            File::Kept { name, uri } => {
                let params = json!({ "uri": uri });
                let read = this
                    .update(cx, |this, cx| this.ask("resources/read".into(), params, cx))
                    .map_err(gone)?;
                let read = read.await.map_err(|_| "its server did not give it")?;
                let bytes = File::bytes(&read["contents"][0]).ok_or("its server gave no file")?;
                (name, bytes)
            }
            File::Linked(url) => {
                let opened = this.update(cx, |this, cx| this.browse(&url, cx));
                return match opened.map_err(gone)? {
                    true => Ok(()),
                    false => Err("a link was just opened".to_owned()),
                };
            }
        };
        let picked = cx
            .update(|_, cx| {
                let dir = dirs::download_dir().or_else(dirs::home_dir);
                cx.prompt_for_new_path(&dir.unwrap_or_default(), Some(&name))
            })
            .map_err(gone)?;
        let Ok(Ok(Some(to))) = picked.await else {
            return Err("the user did not save it".to_owned());
        };
        let written = cx
            .background_executor()
            .spawn(async move { std::fs::write(to, bytes) })
            .await;
        written.map_err(|why| {
            let why = why.to_string();
            let said = why.clone();
            cx.update(|_, cx| {
                menubar::workspace(cx, |root, window, cx| {
                    root.show_error("Cannot save the file".into(), said, window, cx)
                })
            })
            .ok();
            why
        })
    }

    /// Pass a request to the page's server, which answers it.
    fn pass(&mut self, id: Value, method: String, params: Value, cx: &mut Context<Self>) {
        let answer = self.ask(method, params, cx);
        let asker = self.asker();
        cx.spawn(async move |this, cx| {
            let answer = answer.await;
            this.update(cx, |this, cx| {
                if this.asker() == asker {
                    this.answer(id, answer, cx);
                }
            })
            .ok();
        })
        .detach();
    }

    /// Make a request of the page's server: its result, or the JSON-RPC error
    /// it came to.
    fn ask(
        &self,
        method: String,
        params: Value,
        cx: &mut Context<Self>,
    ) -> impl Future<Output = Result<Value, Value>> + use<> {
        let source = &self.source;
        let (server, project) = (source.call.server.clone(), source.project.clone());
        let answer = Host::ask(cx, source.machine, move |ticket| apps::Request::request {
            server,
            project,
            method,
            params: params.to_string(),
            ticket,
        });
        async move {
            let lost = || json!({ "code": INTERNAL, "message": "the server is not reachable" });
            let read = |text: String| serde_json::from_str::<Value>(&text);
            match answer.await {
                Ok(Event::Answered {
                    answer: Ok(result), ..
                }) => read(result).map_err(|_| lost()),
                Ok(Event::Answered {
                    answer: Err(error), ..
                }) => Err(read(error).unwrap_or_else(|_| lost())),
                _ => Err(lost()),
            }
        }
    }

    /// Open the link `params` names in the browser. Refused unless the user is
    /// at the page, and for one right after another.
    fn follow(&mut self, params: &Value, window: &Window, cx: &mut Context<Self>) -> bool {
        let url = params["url"]
            .as_str()
            .and_then(|url| url::Url::parse(url).ok());
        let Some(url) = url.filter(|url| ["https", "http", "mailto"].contains(&url.scheme()))
        else {
            return false;
        };
        self.attended(window) && self.browse(url.as_str(), cx)
    }

    /// Open `url` in the browser, unless one was just opened.
    fn browse(&mut self, url: &str, cx: &mut Context<Self>) -> bool {
        if self.linked.is_some_and(|last| last.elapsed() < LINK_GAP) {
            return false;
        }
        self.linked = Some(Instant::now());
        cx.open_url(url);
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
        self.changed(cx);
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
        Shown::track(self, window, cx);
        if self.browser.is_none() {
            match &self.loaded {
                Some(Ok(Loaded { page, .. })) => self.open(&page.clone(), window, cx),
                None if !self.loading => self.load(cx),
                _ => {}
            }
        }
        self.tell(cx);
        let theme = Theme::of(cx).clone();
        let column = self.fit == Fit::Column;
        let border = column && self.border;
        let failed = match &self.loaded {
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
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.load(cx);
                            cx.notify();
                        })),
                )
                .into_any_element();
        }
        // Another width lays the page out another way.
        let width = self.bounds.get().size.width;
        let still = self
            .still
            .clone()
            .filter(|still| width == px(0.) || (still.size.width - width).abs() < px(1.));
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
                    .children(still.map(|still| {
                        div()
                            .absolute()
                            .inset_0()
                            .overflow_hidden()
                            .bg(theme.bg)
                            .block_mouse_except_scroll()
                            .child(img(still.image).w_full().h(still.size.height))
                    }))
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

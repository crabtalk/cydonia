//! Browser commands for a right-panel tab, an app's page, a canvas web frame or
//! a design's artboard.
//!
//! Elements are addressed by the number a read gave them. Every script derives
//! the list with [`FIND`], so a number from a read names the same element when
//! the next call derives the list again.
//!
//! Scripts run through [`WebView::eval`], which exists only once a render has
//! built the page: a tab whose panel is not on screen has none.

use crate::{
    model::{
        host::Host,
        media::Png as _,
        mirror::{Mirror, Tracked},
        project::Machine,
        settings::Browsing,
        workspace::Entry,
    },
    view::{
        component::{browser::Browser, panel::Panel},
        design::preview::{self, LiveArtboard},
        kit::web::app::AppFrame,
        pane::Tab,
        window::root::Cydonia,
    },
};
use artifact::kind::Kind;
use base64::{Engine as _, engine::general_purpose::STANDARD};
use bezel::gpui::{AnyWindowHandle, App, AsyncApp, Context, Entity, WeakEntity, Window};
use browser::WebView;
use futures::StreamExt as _;
use protocol::{
    artboards, browser as tabs,
    window::{Act, Artboard, Image, Page, Target},
};
use serde::{Deserialize, de::DeserializeOwned};
use serde_json::Value;
use std::{borrow::Cow, fmt::Write as _, path::Path, time::Duration};

/// Characters of a page's text a read carries. Sliced in the page, so the rest
/// never crosses the bridge.
const MAX_TEXT: usize = 8000;

/// Elements listed per read.
const MAX_ELEMENTS: usize = 200;

/// How long one script may run.
const EVAL: Duration = Duration::from_secs(10);

/// How long a tab is given to build its page after it is opened.
const BUILT: Duration = Duration::from_secs(12);

/// How long a page is given to finish loading after an action.
const SETTLE: Duration = Duration::from_secs(10);

const STEP: Duration = Duration::from_millis(100);

const FIND: &str = r#"const found = (() => {
  const pick = 'a[href], button, input, select, textarea, summary, [role=button], [role=link], [role=tab], [role=checkbox], [role=menuitem], [role=textbox], [contenteditable=""], [contenteditable=true], [onclick]';
  const out = [];
  for (const el of document.querySelectorAll(pick)) {
    if (out.length >= $MAX_ELEMENTS) break;
    if (el.disabled) continue;
    const box = el.getBoundingClientRect();
    if (box.width < 1 || box.height < 1) continue;
    const style = getComputedStyle(el);
    if (style.visibility === 'hidden' || style.opacity === '0') continue;
    out.push(el);
  }
  return out;
})();"#;

const SNAPSHOT: &str = r#"(() => { try {
  $FIND
  const listed = found.map((el, i) => {
    const tail = el.tagName === 'A' ? (el.getAttribute('href') || '').split(/[?#]/)[0].split('/').filter(Boolean).pop() : '';
    const name = (el.getAttribute('aria-label') || el.placeholder || el.innerText || el.value || el.alt || el.title || tail || '').replace(/\s+/g, ' ').trim().slice(0, 100);
    return { i, tag: el.tagName.toLowerCase(), kind: el.type || el.getAttribute('role') || null, name };
  });
  const text = (document.body ? document.body.innerText : '').replace(/\n\s*\n\s*\n+/g, '\n\n').trim();
  return { url: location.href, title: document.title, text: text.slice(0, $MAX_TEXT), truncated: text.length > $MAX_TEXT, elements: listed };
} catch (e) { return { url: location.href, title: document.title, text: String(e), elements: [] }; } })()"#;

const CLICK: &str = r#"(() => { try {
  $FIND
  const el = found[$N];
  if (!el) return 'gone';
  el.scrollIntoView({ block: 'center' });
  el.click();
  return 'ok';
} catch (e) { return String(e); } })()"#;

const FILL: &str = r#"(() => { try {
  $FIND
  const el = found[$N];
  if (!el) return 'gone';
  el.scrollIntoView({ block: 'center' });
  el.focus();
  const text = $TEXT;
  if (el.isContentEditable) el.textContent = text;
  else {
    // A framework's input tracks its value through the prototype's setter and
    // ignores a plain assignment.
    const own = Object.getOwnPropertyDescriptor(Object.getPrototypeOf(el), 'value');
    if (own && own.set) own.set.call(el, text); else el.value = text;
  }
  el.dispatchEvent(new Event('input', { bubbles: true }));
  el.dispatchEvent(new Event('change', { bubbles: true }));
  if ($ENTER) {
    const key = { key: 'Enter', code: 'Enter', keyCode: 13, which: 13, bubbles: true, cancelable: true };
    // A field that handled Return itself has submitted already.
    const handled = !el.dispatchEvent(new KeyboardEvent('keydown', key));
    el.dispatchEvent(new KeyboardEvent('keypress', key));
    el.dispatchEvent(new KeyboardEvent('keyup', key));
    if (!handled && el.form && el.form.requestSubmit) el.form.requestSubmit();
  }
  return 'ok';
} catch (e) { return String(e); } })()"#;

const SCROLL: &str = r#"(() => { try {
  const page = document.scrollingElement || document.documentElement;
  const was = page.scrollTop;
  page.scrollTop += window.innerHeight * $PAGES;
  // An app-shell layout scrolls a container rather than the document.
  if (page.scrollTop === was) {
    const inner = [...document.querySelectorAll('*')]
      .filter((el) => el.scrollHeight > el.clientHeight + 20 && /auto|scroll/.test(getComputedStyle(el).overflowY))
      .sort((a, b) => b.clientHeight - a.clientHeight)[0];
    if (inner) inner.scrollTop += inner.clientHeight * $PAGES;
  }
  return 'ok';
} catch (e) { return String(e); } })()"#;

const INSPECT: &str = include_str!("inspect.js");

const EVALUATE: &str = r#"(async () => {
  const value = await (
$SCRIPT
);
  const json = JSON.stringify(value ?? null);
  if (json === undefined) throw new Error('result has no JSON representation');
  if (json.length > 16000) throw new Error('result exceeds 16000 characters; return a smaller selection');
  return { url: location.href, result: JSON.parse(json) };
})()"#;

/// A page running, and what holds it.
struct Live {
    view: Entity<WebView>,
    /// Whether it is an app's, in a frame of the view's page.
    app: bool,
}

impl From<Entity<WebView>> for Live {
    fn from(view: Entity<WebView>) -> Self {
        Self { view, app: false }
    }
}

impl Live {
    /// `js`, an expression, as the view's main frame runs it in the page.
    fn inside<'a>(&self, js: &'a str) -> Cow<'a, str> {
        match self.app {
            true => format!("app.run({})", Value::from(js)).into(),
            false => js.into(),
        }
    }
}

#[derive(Deserialize)]
struct Evaluation {
    url: String,
    result: Value,
}

#[derive(Deserialize)]
struct Snapshot {
    url: String,
    title: String,
    text: String,
    #[serde(default)]
    truncated: bool,
    elements: Vec<Element>,
}

#[derive(Deserialize)]
struct Element {
    i: usize,
    tag: String,
    kind: Option<String>,
    name: String,
}

fn script(js: &str) -> String {
    js.replace("$FIND", FIND)
        .replace("$MAX_ELEMENTS", &MAX_ELEMENTS.to_string())
        .replace("$MAX_TEXT", &MAX_TEXT.to_string())
}

impl Cydonia {
    /// Answer the window's `browser` and `artboards` services, one call of
    /// each at a time. Called once, with the window.
    pub(crate) fn take_browser(&self, window: &Window, cx: &mut Context<Self>) {
        let window = window.window_handle();
        let mut asks = Host::serve::<tabs::Service>(cx);
        cx.spawn(async move |this, cx| {
            while let Some((machine, request, reply)) = asks.next().await {
                let answer = match request {
                    tabs::Request::act { project, tab, act } => tabs::Response::act(
                        on_tab(&this, window, machine, &project, tab, act, cx).await,
                    ),
                    tabs::Request::app { project, page, act } => {
                        tabs::Response::app(on_app(&this, machine, &project, page, act, cx).await)
                    }
                    tabs::Request::Snapshot => tabs::Response::Snapshot(()),
                };
                let _ = reply.send(Ok(answer));
                if this.upgrade().is_none() {
                    return;
                }
            }
        })
        .detach();
        let mut artboards = Host::serve::<artboards::Service>(cx);
        cx.spawn(async move |this, cx| {
            while let Some((machine, request, reply)) = artboards.next().await {
                let answer = match request {
                    artboards::Request::act {
                        project,
                        artboard,
                        act,
                    } => artboards::Response::act(
                        on_artboard(&this, window, machine, &project, artboard, act, cx).await,
                    ),
                    artboards::Request::Snapshot => artboards::Response::Snapshot(()),
                };
                let _ = reply.send(Ok(answer));
                if this.upgrade().is_none() {
                    return;
                }
            }
        })
        .detach();
    }

    fn shown_frame(
        &mut self,
        machine: Machine,
        project: &Path,
        canvas: &str,
        node: &str,
        cx: &mut Context<Self>,
    ) -> Result<Entity<crate::view::canvas::web::Page>, String> {
        let project = self
            .workspace
            .update(cx, |workspace, _| workspace.intern(machine, project));
        for leaf in self.shown_tabs(cx) {
            if let Some(view) = leaf.read(cx).canvas_shown(cx) {
                let view = view.read(cx);
                if view.canvas.id == canvas && view.canvas.project == project {
                    return view.web_frame(node, cx);
                }
            }
        }
        Err("the canvas is not showing; open it to use its web frame".into())
    }

    fn shown_tabs(&self, cx: &App) -> Vec<Entity<Tab>> {
        let Some(space) = self.arrangement(cx).filter(|_| !self.library_shown(cx)) else {
            return Vec::new();
        };
        let fronts = space
            .zoomed()
            .map_or_else(|| space.tree.fronts(), |entry| vec![entry]);
        self.leaves
            .get(self.focused)
            .into_iter()
            .chain(
                self.leaves
                    .iter()
                    .enumerate()
                    .filter_map(|(ix, leaf)| (ix != self.focused).then_some(leaf)),
            )
            .filter(|leaf| fronts.contains(&leaf.read(cx).entry))
            .cloned()
            .collect()
    }

    /// The app pages running that `machine`'s project at `project` reaches, and
    /// where each is: those in tabs, on this machine alone, and those in the
    /// project's sessions.
    fn app_pages(
        &self,
        machine: Machine,
        project: &Path,
        cx: &App,
    ) -> Vec<(Entity<AppFrame>, String)> {
        let shown = self.shown_tabs(cx);
        let workspace = self.workspace.read(cx);
        let mut pages = Vec::new();
        for leaf in &self.leaves {
            let tab = leaf.read(cx);
            if machine == Machine::Local {
                let front = tab.page_shown(cx).filter(|_| shown.contains(leaf));
                pages.extend(tab.app_pages.iter().filter_map(|page| {
                    let place = match front.as_ref() == Some(page) {
                        true => "in a tab, front",
                        false => "in a tab",
                    };
                    Some((page.read(cx).live(cx)?, place.to_owned()))
                }));
            }
            for view in &tab.sessions {
                let view = view.read(cx);
                let held = view.session.machine == machine
                    && workspace
                        .project_of(view.session)
                        .is_some_and(|ix| workspace.projects[ix].path == project);
                if !held {
                    continue;
                }
                let place = workspace
                    .session(view.session, cx)
                    .and_then(|chat| chat.number.as_ref())
                    .map_or("in a session".to_owned(), |number| format!("in {number}"));
                let live = view.state.live_pages(cx);
                pages.extend(live.into_iter().map(|page| (page, place.clone())));
            }
        }
        pages
    }

    fn design_artboard(
        &mut self,
        machine: Machine,
        project: &Path,
        id: &str,
        artboard: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<(LiveArtboard, bool), String> {
        let project = self
            .workspace
            .update(cx, |workspace, _| workspace.intern(machine, project));
        let root = self
            .workspace
            .read(cx)
            .project(project)
            .ok_or("design project is closed")?
            .local_root(cx);
        let entry = Entry {
            project,
            kind: Kind::Design,
            id: id.to_owned(),
        };
        let design = self
            .workspace
            .read(cx)
            .design_entity(&entry)
            .ok_or("design is no longer available")?
            .read(cx)
            .clone();
        let artboard = design
            .artboards
            .iter()
            .find(|held| held.id == artboard)
            .ok_or_else(|| format!("no artboard {artboard} in this design"))?;
        for leaf in self.shown_tabs(cx) {
            if let Some(view) = leaf.read(cx).design_shown(cx) {
                let view = view.read(cx);
                if view.entry.id == id
                    && view.entry.project == project
                    && let Some(live) = view.live_artboard(&artboard.id, design.viewport, cx)
                {
                    return Ok((live, false));
                }
            }
        }
        let folder = root
            .place(Kind::Design, id)
            .ok_or("design directory is unavailable")?;
        let live = preview::open(&folder, artboard, design.viewport, false, window, cx)?;
        self.tool_pages.push(live.browser.clone());
        cx.notify();
        Ok((live, true))
    }

    /// Have the mirror track design `id` of `machine`'s project at
    /// `project`; `None` on this machine.
    fn track_design(
        &mut self,
        machine: Machine,
        project: &Path,
        id: &str,
        cx: &mut Context<Self>,
    ) -> Option<Entity<Tracked>> {
        let project = self
            .workspace
            .update(cx, |workspace, _| workspace.intern(machine, project));
        let folder = self
            .workspace
            .read(cx)
            .project(project)?
            .local_root(cx)
            .place(Kind::Design, id)?;
        Mirror::track(cx, &folder)
    }

    /// The right panel of `machine`'s open project at `path`.
    fn project_panel(
        &mut self,
        machine: Machine,
        path: &Path,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<Entity<Panel>> {
        let id = self
            .workspace
            .update(cx, |workspace, _| workspace.intern(machine, path));
        let project = (machine, self.workspace.read(cx).project(id)?.path.clone());
        let place = if self
            .workspace
            .read(cx)
            .active_project()
            .is_some_and(|active| active.id == id)
        {
            self.shell_cwd(cx).unwrap_or(project)
        } else {
            project
        };
        Some(self.right_panel(place, window, cx))
    }
}

async fn on_artboard(
    this: &WeakEntity<Cydonia>,
    window: AnyWindowHandle,
    machine: Machine,
    project: &Path,
    artboard: Artboard,
    act: Act,
    cx: &mut AsyncApp,
) -> Result<Page, String> {
    match artboard {
        Artboard::Frame {
            canvas,
            number,
            node,
        } => {
            let frame = this
                .update(cx, |this, cx| {
                    this.shown_frame(machine, project, &canvas, &node, cx)
                })
                .map_err(|error| error.to_string())??;
            let page = Live::from(frame.read_with(cx, |frame, _| frame.webview())?);
            if !frame.read_with(cx, |frame, cx| frame.ready(cx)) {
                return Err(
                    "web frame has no live page; bring it into view and wait for it to load".into(),
                );
            }
            let address = format!("canvas #{number}, node {node}");
            match act {
                Act::Console { levels, since } => {
                    check_page(&page, cx).await?;
                    Ok(Page::said(frame.read_with(cx, |frame, _| {
                        frame.console.read(&levels, since)
                    })))
                }
                act => on_page(&address, &page, act, cx).await,
            }
        }
        Artboard::Design {
            design,
            number,
            artboard,
        } => {
            // Another machine's artboard is read from the mirror, once every
            // file of its design is there.
            let tracked = this
                .update(cx, |this, cx| {
                    this.track_design(machine, project, &design, cx)
                })
                .map_err(|error| error.to_string())?;
            if let Some(tracked) = &tracked {
                let ready = tracked.update(cx, |tracked, _| tracked.ready());
                ready
                    .await
                    .map_err(|_| "the design's files did not arrive".to_owned())?;
            }
            let (live, temporary) = window
                .update(cx, |_, window, cx| {
                    this.update(cx, |this, cx| {
                        this.design_artboard(machine, project, &design, &artboard, window, cx)
                    })
                })
                .map_err(|error| error.to_string())?
                .map_err(|error| error.to_string())??;
            let address = format!("design #{number}, artboard {artboard}");
            let page = Live::from(live.browser.clone());
            let answer = match live.ready(cx).await {
                Err(error) => Err(error),
                Ok(()) => match act {
                    Act::Console { levels, since } => check_page(&page, cx)
                        .await
                        .map(|_| Page::said(live.console.borrow().read(&levels, since))),
                    act => on_page(&address, &page, act, cx).await,
                },
            };
            if temporary {
                let _ = this.update(cx, |this, cx| {
                    this.tool_pages.retain(|page| *page != live.browser);
                    cx.notify();
                });
            }
            answer
        }
    }
}

async fn on_tab(
    this: &WeakEntity<Cydonia>,
    window: AnyWindowHandle,
    machine: Machine,
    project: &Path,
    tab: Option<u64>,
    act: Act,
    cx: &mut AsyncApp,
) -> Result<Page, String> {
    let panel = window
        .update(cx, |_, window, cx| {
            this.update(cx, |this, cx| {
                this.project_panel(machine, project, window, cx)
            })
        })
        .ok()
        .and_then(Result::ok)
        .flatten()
        .ok_or_else(|| format!("cydonia does not have {} open", project.display()))?;
    let browsing = cx.update(|cx| cx.try_global::<Browsing>().cloned().unwrap_or_default());
    if let Act::Open(url) = &act {
        refuse_blocked(&browsing, url)?;
        window
            .update(cx, |_, window, cx| {
                panel.update(cx, |panel, cx| panel.restore_tabs(window, cx));
            })
            .map_err(|error| error.to_string())?;
    }
    // The tab's address as the call arrives: a page an agent is refused is
    // judged by where it is, not by where the call says it is going.
    if !matches!(act, Act::Tabs) && (tab.is_some() || !matches!(act, Act::Open(_))) {
        let browser = pick(&panel, tab, cx)?;
        let url = browser.read_with(cx, |browser, _| browser.url().to_owned());
        refuse_blocked(&browsing, &url)?;
    }
    match act {
        Act::Tabs => {
            let mut listed = panel.read_with(cx, tabs);
            let pages = this
                .read_with(cx, |this, cx| {
                    this.app_pages(machine, project, cx)
                        .into_iter()
                        .map(|(page, place)| {
                            let page = page.read(cx);
                            let (server, title) = page.named();
                            format!("\n- app {}: {server} — {title} ({place})", page.id)
                        })
                        .collect::<String>()
                })
                .map_err(|error| error.to_string())?;
            if !pages.is_empty() {
                let _ = write!(listed, "\n\napp pages running:{pages}");
            }
            Ok(Page::said(listed))
        }
        Act::Open(url) => {
            refuse_blocked(&browsing, &url)?;
            let browser = match tab {
                Some(_) => {
                    let browser = pick(&panel, tab, cx)?;
                    browser.update(cx, |browser, cx| browser.navigate(url, cx));
                    browser
                }
                None => match showing(&panel, &url, cx) {
                    Some(browser) => browser,
                    None => panel
                        .update(cx, |panel, cx| panel.open_browser(url, cx))
                        .ok_or("browser tabs are switched off in cydonia's settings")?,
                },
            };
            panel.update(cx, |panel, cx| panel.activate_browser(&browser, cx));
            this.update(cx, |this, cx| this.reveal_browser_panel(&panel, cx))
                .map_err(|error| error.to_string())?;
            let page = built(&browser, cx).await?;
            settle(&page, cx).await;
            let address = browser.read_with(cx, |browser, _| format!("tab {}", browser.id));
            read(&address, &page, cx).await.map(Page::said)
        }
        Act::Console { levels, since } => {
            let browser = pick(&panel, tab, cx)?;
            Ok(Page::said(browser.read_with(cx, |browser, cx| {
                browser.console(&levels, since, cx)
            })))
        }
        act => {
            let browser = pick(&panel, tab, cx)?;
            let page = built(&browser, cx).await?;
            let address = browser.read_with(cx, |browser, _| format!("tab {}", browser.id));
            on_page(&address, &page, act, cx).await
        }
    }
}

async fn on_app(
    this: &WeakEntity<Cydonia>,
    machine: Machine,
    project: &Path,
    id: u64,
    act: Act,
    cx: &mut AsyncApp,
) -> Result<Page, String> {
    let page = this
        .read_with(cx, |this, cx| {
            this.app_pages(machine, project, cx)
                .into_iter()
                .map(|(page, _)| page)
                .find(|page| page.read(cx).id == id)
        })
        .map_err(|error| error.to_string())?
        .ok_or_else(|| {
            format!("app page {id} is not running; browser_tabs lists those that are")
        })?;
    if let Act::Console { levels, since } = &act {
        return Ok(Page::said(
            page.read_with(cx, |page, _| page.console.read(levels, *since)),
        ));
    }
    let view = page
        .read_with(cx, |page, _| page.webview())
        .ok_or("the app's page is not running")?;
    let live = Live { view, app: true };
    settle(&live, cx).await;
    on_page(&format!("app {id}"), &live, act, cx).await
}

async fn check_page(page: &Live, cx: &mut AsyncApp) -> Result<String, String> {
    let url: String = eval(page, "location.href", cx).await?;
    let browsing = cx.update(|cx| cx.try_global::<Browsing>().cloned().unwrap_or_default());
    refuse_blocked(&browsing, &url)?;
    Ok(url)
}

async fn on_page(address: &str, page: &Live, act: Act, cx: &mut AsyncApp) -> Result<Page, String> {
    check_page(page, cx).await?;
    let text = match act {
        Act::Read => read(address, page, cx).await,
        Act::Screenshot => {
            settle(page, cx).await;
            check_page(page, cx).await?;
            let task = page.view.read_with(cx, |view, cx| view.snapshot(cx));
            let image = task.await?;
            let bytes = cx
                .background_executor()
                .spawn(async move { image.png().map_err(|error| error.to_string()) })
                .await?;
            let url = check_page(page, cx).await?;
            let mut answer = Page::said(format!("{address}: {url}"));
            answer.images.push(Image {
                data: STANDARD.encode(bytes),
                mime_type: "image/png".to_owned(),
            });
            return Ok(answer);
        }
        Act::Evaluate(js) => evaluate(address, page, &js, cx).await,
        Act::Inspect(target) => {
            let target = match target {
                Target::Selector(selector) => format!(
                    "document.querySelector({})",
                    serde_json::to_string(&selector).unwrap()
                ),
                Target::Element(element) => format!("found[{element}]"),
            };
            let js = script(INSPECT).replace("$TARGET", &target);
            evaluate(address, page, &js, cx).await
        }
        Act::Click(element) => {
            let js = script(CLICK).replace("$N", &element.to_string());
            act_on(address, page, &js, element, cx).await
        }
        Act::Type {
            element,
            text,
            enter,
        } => {
            let js = script(FILL)
                .replace("$N", &element.to_string())
                .replace(
                    "$TEXT",
                    &serde_json::to_string(&text).unwrap_or_else(|_| "''".into()),
                )
                .replace("$ENTER", if enter { "true" } else { "false" });
            act_on(address, page, &js, element, cx).await
        }
        Act::Scroll(pages) => {
            let js = SCROLL.replace("$PAGES", &format!("{:.2}", pages.clamp(-20., 20.)));
            act_on(address, page, &js, 0, cx).await
        }
        Act::Tabs | Act::Open(_) | Act::Console { .. } => {
            Err("command does not operate on this page".into())
        }
    };
    text.map(Page::said)
}

fn refuse_blocked(browsing: &Browsing, url: &str) -> Result<(), String> {
    match browsing.blocks(url) {
        true => Err(format!(
            "{url} is on a site the user has kept agents off in cydonia's settings"
        )),
        false => Ok(()),
    }
}

/// Run `js` in the page and read it after navigation settles.
async fn act_on(
    address: &str,
    page: &Live,
    js: &str,
    element: usize,
    cx: &mut AsyncApp,
) -> Result<String, String> {
    match eval::<String>(page, js, cx).await?.as_str() {
        "ok" => {}
        "gone" => {
            return Err(format!(
                "element {element} is not on the page any more; read the page for its current elements"
            ));
        }
        other => return Err(other.to_owned()),
    }
    // A click that navigates starts its load a moment after the script ends.
    cx.background_executor()
        .timer(Duration::from_millis(300))
        .await;
    settle(page, cx).await;
    read(address, page, cx).await
}

/// The browser tab `tab` names, else the panel's front one, else its first.
fn pick(
    panel: &Entity<Panel>,
    tab: Option<u64>,
    cx: &mut AsyncApp,
) -> Result<Entity<Browser>, String> {
    let browsers = panel.read_with(cx, |panel, _| panel.browsers());
    let found = match tab {
        Some(id) => cx.update(|cx| {
            browsers
                .iter()
                .find(|(browser, _)| browser.read(cx).id == id)
                .map(|(browser, _)| browser.clone())
        }),
        None => browsers
            .iter()
            .find(|(_, front)| *front)
            .or(browsers.first())
            .map(|(browser, _)| browser.clone()),
    };
    found.ok_or_else(|| match tab {
        Some(id) => format!("no browser tab {id} in this project; browser_tabs lists them"),
        None => "no browser tab open in this project; browser_open opens one".to_owned(),
    })
}

/// The project's tab already at `url`, fragments aside, the front one first.
fn showing(panel: &Entity<Panel>, url: &str, cx: &mut AsyncApp) -> Option<Entity<Browser>> {
    let wanted = same_page(url);
    let mut browsers = panel.read_with(cx, |panel, _| panel.browsers());
    browsers.sort_by_key(|(_, front)| !*front);
    cx.update(|cx| {
        browsers
            .into_iter()
            .map(|(browser, _)| browser)
            .find(|browser| same_page(browser.read(cx).url()) == wanted)
    })
}

/// `url` as two addresses of one page compare: parsed, without its fragment.
fn same_page(url: &str) -> String {
    match url::Url::parse(url) {
        Ok(mut url) => {
            url.set_fragment(None);
            url.into()
        }
        Err(_) => url.to_owned(),
    }
}

/// The tab's page, waiting a moment for a render to build it.
async fn built(browser: &Entity<Browser>, cx: &mut AsyncApp) -> Result<Live, String> {
    let mut waited = Duration::ZERO;
    loop {
        if let Some(page) = browser.read_with(cx, |browser, _| browser.webview()) {
            let ready = page.read_with(cx, |page, _| {
                if let Some(error) = &page.error {
                    Err(format!("browser unavailable: {error}"))
                } else {
                    Ok(page.can_evaluate())
                }
            })?;
            if ready {
                return Ok(page.into());
            }
        }
        if waited >= BUILT {
            return Err(
                "the browser page did not become ready; show its panel to start it, \
                or check the tab for a runtime error"
                    .to_owned(),
            );
        }
        cx.background_executor().timer(STEP).await;
        waited += STEP;
    }
}

/// Wait for the page to stop loading, up to [`SETTLE`].
async fn settle(page: &Live, cx: &mut AsyncApp) {
    let mut waited = Duration::ZERO;
    while waited < SETTLE && page.view.read_with(cx, |page, _| page.is_loading()) {
        cx.background_executor().timer(STEP).await;
        waited += STEP;
    }
}

async fn eval<T: DeserializeOwned + 'static>(
    page: &Live,
    js: &str,
    cx: &mut AsyncApp,
) -> Result<T, String> {
    let js = page.inside(js);
    let task = page.view.read_with(cx, |view, cx| {
        if let Some(error) = &view.error {
            return Err(format!("browser unavailable: {error}"));
        }
        Ok(match page.app {
            true => view.eval_async::<T>(&js, EVAL, cx),
            false => view.eval::<T>(&js, EVAL, cx),
        })
    })?;
    task.await
        .map_err(|error| format!("the page did not answer: {error}"))
}

async fn evaluate(
    address: &str,
    page: &Live,
    js: &str,
    cx: &mut AsyncApp,
) -> Result<String, String> {
    let js = EVALUATE.replace("$SCRIPT", js);
    let task = page.view.read_with(cx, |view, cx| {
        view.eval_async::<Evaluation>(&page.inside(&js), EVAL, cx)
    });
    let result = task.await.map_err(|error| format!("JavaScript: {error}"))?;
    let browsing = cx.update(|cx| cx.try_global::<Browsing>().cloned().unwrap_or_default());
    refuse_blocked(&browsing, &result.url)?;
    Ok(format!(
        "{address}: {}\n\n{}",
        result.url,
        serde_json::to_string_pretty(&result.result).unwrap()
    ))
}

async fn read(address: &str, page: &Live, cx: &mut AsyncApp) -> Result<String, String> {
    let page: Snapshot = eval(page, &script(SNAPSHOT), cx).await?;
    let browsing = cx.update(|cx| cx.try_global::<Browsing>().cloned().unwrap_or_default());
    refuse_blocked(&browsing, &page.url)?;
    Ok(described(address, &page))
}

fn described(address: &str, page: &Snapshot) -> String {
    let mut out = format!("{address}: {}\n{}\n\n{}", page.title, page.url, page.text);
    if page.truncated {
        out.push_str("\n\n[text truncated; scroll to reach the rest]");
    }
    if !page.elements.is_empty() {
        out.push_str("\n\nelements:");
        for element in &page.elements {
            let _ = write!(out, "\n[{}] {}", element.i, element.tag);
            if let Some(kind) = &element.kind {
                let _ = write!(out, " ({kind})");
            }
            if !element.name.is_empty() {
                let _ = write!(out, " {}", element.name);
            }
        }
    }
    out
}

fn tabs(panel: &Panel, cx: &App) -> String {
    let browsers = panel.browsers();
    if browsers.is_empty() {
        return "no browser tabs open in this project".to_owned();
    }
    browsers
        .iter()
        .map(|(browser, front)| {
            let browser = browser.read(cx);
            format!(
                "- tab {}: {} — {}{}",
                browser.id,
                browser.title(),
                browser.url(),
                if *front { " (front)" } else { "" }
            )
        })
        .collect::<Vec<_>>()
        .join("\n")
}

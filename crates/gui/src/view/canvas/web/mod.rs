use crate::{
    model::{
        file::File,
        file_url,
        host::Host,
        mirror::Mirror,
        previews::{Previews, Saved, Slot, WIDTH},
        project::Machine,
        watch::directory::Directory,
        workspace::references,
    },
    view::{
        canvas::CanvasView,
        kit::web::{Navigation, WebPresentation, console::ConsoleLog},
    },
};
use artifact::{
    canvas::web::{self, Frame, Source},
    web::{self as page, Viewport},
};
#[cfg(not(target_os = "linux"))]
use bezel::gpui::{Bounds, point, size};
use bezel::{
    gpui::{
        AnyElement, App, AppContext as _, Context, Entity, FocusHandle, Focusable as _, ObjectFit,
        Render, RenderImage, StyledImage as _, Subscription, Task, Window, actions, div, img,
        prelude::*, px,
    },
    theme::{TextStyle, Theme, Typeset as _},
};
use browser::{Request, Response, WebView, WebViewEvent};
use canvas::{
    Change,
    kind::{self, Card, Chrome},
    model::Node,
};
use cupola::client::host::HostId;
use std::{
    cell::RefCell,
    collections::{HashMap, HashSet},
    path::{Path, PathBuf},
    rc::Rc,
    sync::Arc,
};
use url::Url;

/// The key context a web frame's page binds in.
pub(super) const KEY_CONTEXT: &str = "CanvasWebFrame";
/// The scheme a page of another machine's project is loaded on,
/// `cydonia-file://<machine>/<path there>`; the frame answers it with the
/// machine's files under the project.
const SCHEME: &str = "cydonia-file";

actions!(canvas_web, [StopInteracting]);

#[derive(Clone)]
pub(super) struct Frames {
    views: Rc<RefCell<HashMap<String, Entity<Page>>>>,
    root: PathBuf,
}

impl Frames {
    pub(super) fn new(root: PathBuf) -> Self {
        Self {
            views: Rc::default(),
            root,
        }
    }

    pub(super) fn retain(&self, document: &canvas::model::Canvas) {
        self.views
            .borrow_mut()
            .retain(|id, _| document.node(id).is_some_and(|node| node.kind == web::KIND));
    }

    pub(super) fn len(&self) -> usize {
        self.views.borrow().len()
    }

    /// Let go of every page. Each loads again the next time it is drawn.
    pub(super) fn clear(&self) {
        self.views.take();
    }

    pub(super) fn kind(&self) -> kind::Kind {
        let frames = self.clone();
        let exports = self.clone();
        kind::Kind::new(|node, look, _, cx| {
            kind::chrome(Chrome::Outline, node, look.card.zoom, cx)
                .children(look.editor)
                .into_any_element()
        })
        .controls(move |node, card, window, cx| Some(frames.render(node, card, window, cx)))
        .edit(
            kind::Field::new(
                |node| {
                    node.url
                        .clone()
                        .or_else(|| node.file.clone())
                        .unwrap_or_default()
                },
                |node, value| {
                    node.url = Some(value);
                    node.file = None;
                },
            )
            .with_control(|node| {
                if node.file.is_some() {
                    kind::Control::External
                } else {
                    kind::Control::Url
                }
            }),
        )
        .with_export(move |node, cx| exports.snapshot(node, cx))
        .retained()
        .handles(canvas::handle::frame)
        .named_by(|node| Some(Page::title(node, &Frame::try_from(node))))
        .open_in_host()
    }

    /// Start or stop using web frame `node`'s page in place.
    pub(super) fn interact(&self, node: &Node, on: bool, window: &mut Window, cx: &mut App) {
        if let Some(page) = self.views.borrow().get(&node.id) {
            page.update(cx, |page, cx| page.interact(on, window, cx));
        }
    }

    /// Load web frame `node`'s page again, past the cache.
    pub(super) fn reload(&self, node: &Node, cx: &mut App) {
        if let Some(page) = self.views.borrow().get(&node.id) {
            page.update(cx, |page, cx| page.reload(cx));
        }
    }

    fn page(&self, node: &Node, cx: &App) -> Result<Entity<Page>, String> {
        let page = self
            .views
            .borrow()
            .get(&node.id)
            .cloned()
            .ok_or("web frame has not rendered yet")?;
        if Frame::try_from(node) != page.read(cx).frame {
            return Err("web frame source or viewport has changed; waiting for its preview".into());
        }
        Ok(page)
    }

    fn snapshot(&self, node: &Node, cx: &mut App) -> Task<Result<kind::Paint, String>> {
        let page = match self.page(node, cx) {
            Ok(page) => page,
            Err(error) => return Task::ready(Err(error)),
        };
        let page = page.read(cx);
        let browser = match page.webview() {
            Ok(browser) => browser,
            Err(error) => return Task::ready(Err(error)),
        };
        if !page.navigation.ready(browser.read(cx)) {
            return Task::ready(Err("web frame is still loading".into()));
        }
        let snapshot = browser.read(cx).snapshot(cx);
        cx.foreground_executor().spawn(async move {
            let image = snapshot.await?;
            let paint: kind::Paint = Rc::new(move |node, look, _, cx| {
                kind::chrome(Chrome::Outline, node, look.card.zoom, cx)
                    .child(
                        div()
                            .size_full()
                            .relative()
                            .bg(Theme::of(cx).surface_card)
                            .child(
                                img(image.clone())
                                    .size_full()
                                    .object_fit(ObjectFit::Contain),
                            ),
                    )
                    .into_any_element()
            });
            Ok(paint)
        })
    }

    fn render(&self, node: &Node, card: &Card, window: &mut Window, cx: &mut App) -> AnyElement {
        let page = {
            let mut views = self.views.borrow_mut();
            views
                .entry(node.id.clone())
                .or_insert_with(|| {
                    cx.new(|cx| {
                        Page::new(node.clone(), card.clone(), self.root.clone(), window, cx)
                    })
                })
                .clone()
        };
        page.update(cx, |page, cx| page.configure(node, card, window, cx));
        div().absolute().inset_0().child(page).into_any_element()
    }
}

pub(crate) struct Page {
    pub(crate) console: ConsoleLog,
    node: Node,
    card: Card,
    root: PathBuf,
    frame: Result<Frame, String>,
    browser: Option<Entity<WebView>>,
    interactive: bool,
    navigation: Navigation,
    /// The last picture of an HTML file, drawn until its page is loaded.
    picture: Option<Arc<RenderImage>>,
    _settling: Option<Task<()>>,
    focus: FocusHandle,
    /// The file shown, read where it is on this machine.
    source: Option<Entity<File>>,
    /// The directory of the file shown, watched on its machine.
    watched: Option<Entity<Directory>>,
    _file: Option<Subscription>,
    _page: Option<Subscription>,
    source_error: Option<String>,
    presentation_error: Option<String>,
}

impl Page {
    pub(crate) fn webview(&self) -> Result<Entity<WebView>, String> {
        if let Some(error) = self
            .source_error
            .as_ref()
            .or(self.presentation_error.as_ref())
        {
            return Err(error.clone());
        }
        self.browser
            .clone()
            .ok_or_else(|| "web frame is unavailable".into())
    }

    #[cfg(not(target_os = "linux"))]
    pub(crate) fn ready(&self, cx: &App) -> bool {
        self.browser
            .as_ref()
            .is_some_and(|browser| self.navigation.ready(browser.read(cx)))
    }

    fn new(
        node: Node,
        card: Card,
        root: PathBuf,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let mut page = Self {
            frame: Frame::try_from(&node),
            node,
            card,
            root,
            browser: None,
            console: ConsoleLog::default(),
            interactive: false,
            navigation: Navigation::default(),
            picture: None,
            _settling: None,
            focus: cx.focus_handle(),
            source: None,
            watched: None,
            _file: None,
            _page: None,
            source_error: None,
            presentation_error: None,
        };
        cx.global_mut::<Previews>().load();
        cx.on_release(|page: &mut Self, cx| {
            if let Some(picture) = page.picture.take() {
                cx.drop_image(picture, None);
            }
        })
        .detach();
        page.open(window, cx);
        page
    }

    fn title(node: &Node, frame: &Result<Frame, String>) -> String {
        node.label
            .clone()
            .filter(|label| !label.is_empty())
            .unwrap_or_else(|| match frame.as_ref().map(|frame| &frame.source) {
                Ok(Source::File(file)) => file
                    .file_name()
                    .unwrap_or_default()
                    .to_string_lossy()
                    .into_owned(),
                Ok(Source::Url(url)) => url.host_str().unwrap_or("Web page").to_owned(),
                Err(_) => "Web page".into(),
            })
    }

    fn configure(&mut self, node: &Node, card: &Card, window: &mut Window, cx: &mut Context<Self>) {
        let frame = Frame::try_from(node);
        let changed = frame.as_ref().map(|frame| &frame.source)
            != self.frame.as_ref().map(|frame| &frame.source);
        if &self.node != node || self.card.size != card.size || self.card.zoom != card.zoom {
            self.node = node.clone();
            self.card = card.clone();
            self.frame = frame;
            if changed {
                self.open(window, cx);
            }
            self.present(window, cx);
            cx.notify();
        }
    }

    fn open(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.navigation.reset();
        self._file = None;
        self.source = None;
        self.watched = None;
        self.source_error = None;
        let resolved = self
            .frame
            .as_ref()
            .map_err(Clone::clone)
            .and_then(|frame| frame.source.resolve(&self.root));
        let mut resolved = match resolved {
            Ok(resolved) => resolved,
            Err(error) => {
                self.browser = None;
                self._page = None;
                self.source_error = Some(error);
                return;
            }
        };
        let remote = resolved
            .file
            .as_deref()
            .and_then(|file| Mirror::remote(cx, file));
        if let Some((id, file)) = &remote {
            let Some(url) = file_url::from_path(file) else {
                self.source_error = Some("cannot make a URL for the HTML file".into());
                return;
            };
            resolved.url = format!("{SCHEME}://{id}{}", url.path());
        }
        if let Some(page) = &self.browser {
            page.update(cx, |page, _| page.load(resolved.url));
        } else {
            let root = self.root.clone();
            let page = cx.new(|cx| {
                WebView::new(resolved.url, window, cx)
                    .with_read_access(root)
                    .with_scheme(SCHEME)
                    .with_console()
            });
            self._page = Some(cx.subscribe(
                &page,
                |this, page, event: &WebViewEvent, cx| match event {
                    WebViewEvent::Console(message) => this.console.push(message.clone()),
                    WebViewEvent::Load(state) => {
                        this.navigation.update(*state, page.read(cx));
                        cx.notify();
                    }
                    WebViewEvent::Error(_) => cx.notify(),
                    WebViewEvent::Request(request) => this.answer(request.clone(), cx),
                    _ => {}
                },
            ));
            self.browser = Some(page);
        }
        if let Some((id, file)) = remote {
            if let Some(dir) = file.parent()
                && let Some(workspace) = references::current(cx)
            {
                let directory = Directory::open(
                    Machine::Saved(id),
                    dir.to_path_buf(),
                    workspace.downgrade(),
                    cx,
                );
                self._file = Some(cx.observe(&directory, |this, _, cx| this.reload(cx)));
                self.watched = Some(directory);
            }
        } else if let Some(path) = resolved.file
            && let Some(workspace) = references::current(cx)
        {
            let file = File::open(Machine::Local, path, workspace.downgrade(), cx);
            self._file = Some(cx.observe(&file, |this, file, cx| {
                match &file.read(cx).result {
                    Some(Ok(_)) => {
                        this.source_error = None;
                        if let Some(page) = &this.browser {
                            page.update(cx, |page, _| page.reload_bypassing_cache());
                            this.settle(cx);
                        }
                    }
                    Some(Err(error)) => {
                        this.source_error = Some(error.clone());
                    }
                    None => {}
                }
                cx.notify();
            }));
            self.source_error = file
                .read(cx)
                .result
                .as_ref()
                .and_then(|result| result.as_ref().err())
                .cloned();
            self.source = Some(file);
        }
        self.present(window, cx);
        self.settle(cx);
    }

    /// Wait for the page to load: until it has, an HTML file's last picture
    /// is drawn, and then the picture kept of it is taken again. No picture
    /// is kept of a web address.
    fn settle(&mut self, cx: &mut Context<Self>) {
        self.navigation.reset();
        self._settling = None;
        let (Some(browser), Ok(frame)) = (self.browser.clone(), &self.frame) else {
            return self.show_picture(None, cx);
        };
        let Source::File(file) = &frame.source else {
            return self.show_picture(None, cx);
        };
        let height = frame.viewport.height;
        let slot = Slot::new(&self.root.join(file), frame.viewport);
        let last = Previews::read(cx, slot.clone(), WIDTH);
        let navigation = self.navigation.clone();
        self._settling = Some(cx.spawn(async move |this, cx| {
            let last = last.await;
            let _ = this.update(cx, |this, cx| this.show_picture(last, cx));
            let settled = navigation.settled(&browser, cx).await;
            let _ = this.update(cx, |this, cx| this.show_picture(None, cx));
            if settled.is_err() {
                return;
            }
            let snapshot = browser.read_with(cx, |page, cx| page.snapshot(cx)).await;
            if let Ok(image) = snapshot {
                let saved = Saved {
                    revision: String::new(),
                    height,
                    length: None,
                };
                let saving = cx.update(|cx| Previews::save(cx, slot, saved, image, HashSet::new()));
                let _ = saving.await;
            }
        }));
    }

    fn show_picture(&mut self, picture: Option<Arc<RenderImage>>, cx: &mut Context<Self>) {
        if let Some(old) = std::mem::replace(&mut self.picture, picture) {
            cx.drop_image(old, None);
        }
        cx.notify();
    }

    fn present(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let (Some(page), Ok(frame)) = (&self.browser, &self.frame) else {
            return;
        };
        self.presentation_error = page
            .present(frame.viewport, self.interactive, window, cx)
            .err();
    }

    /// Hand the pointer and keys to the page, or take them back. A page still
    /// loading is not handed them.
    fn interact(&mut self, on: bool, window: &mut Window, cx: &mut Context<Self>) {
        let loading = self
            .browser
            .as_ref()
            .is_some_and(|page| page.read(cx).is_loading());
        if self.interactive == on || on && loading {
            return;
        }
        self.interactive = on;
        self.present(window, cx);
        if on {
            if let Some(page) = &self.browser {
                window.focus(&page.focus_handle(cx), cx);
            }
        } else {
            window.focus(&self.focus, cx);
        }
        cx.notify();
    }

    /// Answer the page's `request` with the file it names on its machine,
    /// under the project; anything else is refused.
    fn answer(&self, request: Request, cx: &mut Context<Self>) {
        let Some((id, path)) = Self::requested(&request.url) else {
            request.respond(Response::status(400));
            return;
        };
        let inside = Mirror::remote(cx, &self.root)
            .is_some_and(|(root_id, root)| root_id == id && path.starts_with(root));
        if !inside {
            request.respond(Response::status(403));
            return;
        }
        cx.spawn(async move |_, cx| {
            let response = match Host::read(cx, Machine::Saved(id), path.clone(), u64::MAX).await {
                Ok(body) => Response {
                    status: 200,
                    content_type: Some(page::mime(&path).into()),
                    body,
                },
                Err(_) => Response::status(404),
            };
            request.respond(response);
        })
        .detach();
    }

    /// The machine and the path there a `cydonia-file://` URL names.
    fn requested(url: &str) -> Option<(HostId, PathBuf)> {
        let url = Url::parse(url).ok()?;
        let id = url.host_str()?.parse().ok()?;
        let mut file = file_url::from_path(Path::new("/"))?;
        file.set_path(url.path());
        Some((id, file_url::to_path(&file)?))
    }

    fn reload(&mut self, cx: &mut Context<Self>) {
        if let Some(page) = &self.browser {
            page.update(cx, |page, _| page.reload_bypassing_cache());
            self.settle(cx);
            cx.notify();
        }
    }
}

impl Render for Page {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = Theme::of(cx).clone();
        let loading = self
            .browser
            .as_ref()
            .is_some_and(|page| page.read(cx).is_loading());
        let viewport = self
            .frame
            .as_ref()
            .map(|frame| frame.viewport)
            .unwrap_or_default();
        let scale = (self.card.size.width.as_f32() / viewport.width as f32)
            .min(self.card.size.height.as_f32() / viewport.height as f32)
            .max(0.);
        let body = if let Some(error) = self
            .source_error
            .as_ref()
            .or(self.presentation_error.as_ref())
        {
            div()
                .size_full()
                .flex()
                .items_center()
                .justify_center()
                .p(px(12.))
                .text_style(TextStyle::Callout)
                .text_color(theme.text_faint)
                .child(error.clone())
                .into_any_element()
        } else if let Some(page) = &self.browser {
            div()
                .w(px(viewport.width as f32 * scale))
                .h(px(viewport.height as f32 * scale))
                .relative()
                .children(self.picture.clone().map(|picture| {
                    img(picture)
                        .absolute()
                        .inset_0()
                        .size_full()
                        .object_fit(ObjectFit::Fill)
                }))
                .child(
                    div()
                        .size_full()
                        .when(self.picture.is_some(), |page| page.opacity(0.01))
                        .child(page.clone()),
                )
                .into_any_element()
        } else {
            div().into_any_element()
        };
        div()
            .size_full()
            .relative()
            .key_context(KEY_CONTEXT)
            .track_focus(&self.focus)
            .on_action(
                cx.listener(|this, _: &StopInteracting, window, cx| {
                    this.interact(false, window, cx)
                }),
            )
            .when(self.interactive, |frame| {
                frame.on_mouse_down_out(
                    cx.listener(|this, _, window, cx| this.interact(false, window, cx)),
                )
            })
            .child(
                div()
                    .size_full()
                    .flex()
                    .items_center()
                    .justify_center()
                    .relative()
                    .overflow_hidden()
                    .bg(theme.surface_card)
                    .when(loading && self.picture.is_none(), |frame| {
                        frame.child(
                            div()
                                .absolute()
                                .inset_0()
                                .flex()
                                .items_center()
                                .justify_center()
                                .text_style(TextStyle::Callout)
                                .text_color(theme.text_faint)
                                .child("Loading…"),
                        )
                    })
                    .child(body),
            )
    }
}

impl CanvasView {
    #[cfg(not(target_os = "linux"))]
    pub(crate) fn web_frame(&self, id: &str, cx: &App) -> Result<Entity<Page>, String> {
        let surface = self.surface.read(cx);
        let editor = surface.editor();
        let node = editor
            .painted()
            .node(id)
            .filter(|node| node.kind == web::KIND)
            .ok_or_else(|| format!("no web frame {id} on this canvas"))?;
        let in_view = editor.visible().is_some_and(|(x, y, width, height)| {
            let visible = Bounds::new(point(x, y), size(width, height));
            let frame = Bounds::new(
                point(node.x as f32, node.y as f32),
                size(node.width as f32, node.height as f32),
            );
            !frame.intersect(&visible).is_empty()
        });
        if !in_view {
            return Err("web frame is outside the canvas viewport; bring it into view".into());
        }
        self.pages.page(node, cx)
    }

    pub(super) fn set_web_viewport(
        &mut self,
        id: &str,
        viewport: Viewport,
        cx: &mut Context<Self>,
    ) {
        if self.surface.read(cx).editor().options().read_only {
            return;
        }
        self.surface.update(cx, |surface, cx| {
            surface.update_editor(cx, |editor| {
                let Some(mut node) = editor.canvas().node(id).cloned() else {
                    return;
                };
                node.extra.insert(
                    web::VIEWPORT.into(),
                    serde_json::json!({"width":viewport.width,"height":viewport.height}),
                );
                editor.apply([Change::UpdateNode { node }]);
            })
        });
    }
}

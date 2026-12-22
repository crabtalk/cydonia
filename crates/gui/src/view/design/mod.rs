use crate::{
    model::{
        host::Answered as _,
        media::Png,
        mirror::{Mirror, Tracked},
        workspace::{Entry, Workspace},
    },
    view::{
        design::{
            preview::{LiveArtboard, Preview, Revision, THUMBNAIL_WIDTH},
            toolbar::ViewportButton,
        },
        kit::{
            canvas::{self as canvas_kit, Zoom},
            menu::{self, Act, MenuHost},
            text,
        },
        window::{
            entry::export_rows,
            reach::InWindow,
            root::{Cydonia, NewDesign},
        },
    },
};
use artifact::{
    canvas::web::Source,
    design::{Artboard, Cell, Design},
    web::Viewport,
};
use bezel::{
    gpui::{
        self, App, Bounds, Context, Entity, FocusHandle, Focusable, KeyBinding, PathPromptOptions,
        Render, Size, Subscription, Task, WeakEntity, Window, actions, div, point, prelude::*, px,
        size,
    },
    theme::{TextStyle, Theme, Typeset as _},
    ui::{
        context_menu::{ContextMenu, Place},
        icons,
        input::KEY_CONTEXT,
        menu::Item,
    },
};
use browser::{WebView, WebViewEvent};
use canvas::{CONTEXT as CANVAS, CanvasView as Surface, Document, Opening, keys};
use std::{
    collections::{HashMap, HashSet},
    path::{Path, PathBuf},
    time::Duration,
};

pub(crate) mod preview;
mod surface;
mod toolbar;

const CONTEXT: &str = "DesignArtboard";
const GUTTER: f32 = 16.;
const ZOOM_SETTLE: Duration = Duration::from_millis(150);
/// What one zoom in multiplies an open artboard's magnification by, as the
/// canvas's does its zoom.
const MAGNIFICATION_STEP: f32 = 2.;
/// The scales the zoom menu offers by name.
const MAX_MAGNIFICATION: f32 = 8.;
const PAN_EVAL: Duration = Duration::from_secs(1);

actions!(design_view, [Back, SelectTool, HandTool]);

pub(crate) fn bindings() -> Vec<KeyBinding> {
    let predicate = format!("{CONTEXT} && !{KEY_CONTEXT}");
    let predicate = Some(predicate.as_str());
    let [zoom_in, zoom_out, actual] = if cfg!(target_os = "macos") {
        ["cmd-=", "cmd--", "cmd-0"]
    } else {
        ["ctrl-=", "ctrl--", "ctrl-0"]
    };
    // The canvas's own zoom, bound here too for an expanded artboard, where
    // the canvas is not on screen to take it.
    vec![
        KeyBinding::new("escape", Back, predicate),
        KeyBinding::new(zoom_in, keys::ZoomIn, predicate),
        KeyBinding::new(zoom_out, keys::ZoomOut, predicate),
        KeyBinding::new("shift-1", keys::Fit, predicate),
        KeyBinding::new(actual, keys::ResetZoom, predicate),
        KeyBinding::new("v", SelectTool, predicate),
        KeyBinding::new("h", HandTool, predicate),
    ]
}

pub(crate) struct DesignView {
    pub(crate) entry: Entry,
    source: Entity<Design>,
    /// The design's directory, on its project's machine.
    folder: Option<PathBuf>,
    root: WeakEntity<Cydonia>,
    focus: FocusHandle,
    open: Option<String>,
    /// The artboard opened last, which the one-artboard view goes back to.
    last_open: Option<String>,
    document: Entity<Document>,
    surface: Entity<Surface>,
    viewport_button: Entity<ViewportButton>,
    hover: Option<(Revision, LiveArtboard, Subscription)>,
    available: Size<gpui::Pixels>,
    thumbnails: HashMap<Revision, Result<Preview, String>>,
    details: HashMap<Revision, Detail>,
    zoom_settle: Option<Task<()>>,
    loading: Option<Capture>,
    /// The page an export is rendering, hosted while it does.
    printing: Option<Printing>,
    live: Option<(Revision, Result<LiveArtboard, String>)>,
    /// Redraws the zoom's reading when a pinch magnifies the open artboard.
    magnified: Option<Subscription>,
    menu: ContextMenu<Self, DesignMenu>,
    tool: Tool,
    /// Space is held: the hand stands in for the tool.
    space: bool,
    /// Where the hand's drag last was.
    pan_from: Option<gpui::Point<gpui::Pixels>>,
    error: Option<String>,
    grid: surface::Grid,
    surface_events: Option<Subscription>,
    /// The design's directory as the mirror tracks it, for a design on
    /// another machine.
    _tracked: Option<(Entity<Tracked>, Subscription)>,
}

/// What a press on the design does.
#[derive(Clone, Copy, PartialEq)]
enum Tool {
    /// Opens an artboard, and works the open artboard's page.
    Select,
    /// Pans the canvas, or the open artboard's page.
    Hand,
}

/// Which of the view's menus is up.
#[derive(Clone, PartialEq)]
pub(crate) enum DesignMenu {
    Zoom,
    /// One artboard's, by its id, where it was right-pressed.
    Artboard(String),
    /// The whole design's, right-pressed on the background.
    Design,
}

/// What an export renders the artboards' pages to.
#[derive(Clone, Copy)]
pub(crate) enum Rendered {
    /// One PNG per artboard.
    Png,
    /// One PDF, an artboard a page.
    Pdf,
}

struct Detail {
    requested_width: u32,
    preview: Option<Preview>,
}

/// A page an export is rendering, drawn again as it changes — see
/// [`Capture::_redraw`].
struct Printing {
    browser: Entity<WebView>,
    _redraw: Subscription,
}

struct Capture {
    key: Revision,
    browser: Entity<WebView>,
    /// Draws the view again as the page changes: a page built off screen is
    /// put in the window only by the paint after it, and until then WebKit
    /// answers none of its scripts.
    _redraw: Subscription,
    _task: Task<()>,
}

impl Cydonia {
    pub(crate) fn new_design_action(
        &mut self,
        _: &NewDesign,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(project) = self.workspace.read(cx).active {
            self.new_design(project, window, cx);
        }
    }

    pub(crate) fn new_design(
        &mut self,
        project: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.commit(cx);
        self.select_project(project, cx);
        self.workspace
            .update(cx, |workspace, cx| workspace.new_design(project, cx))
            .answered_in(self, window, cx, |this, made, window, cx| match made {
                Ok(member) => this.land_member(member, window, cx),
                Err(error) => this.show_error("Cannot create design".into(), error, window, cx),
            })
            .detach();
    }
}

impl DesignView {
    pub(crate) fn new(
        entry: Entry,
        source: Entity<Design>,
        folder: Option<PathBuf>,
        root: WeakEntity<Cydonia>,
        workspace: Entity<Workspace>,
        cx: &mut Context<Self>,
    ) -> Self {
        cx.observe(&source, |_, _, cx| cx.notify()).detach();
        let (document, surface) = Self::make_surface(cx);
        cx.observe(&surface, |this, _, cx| {
            if this.open.is_some() {
                return;
            }
            let timer = cx.background_executor().timer(ZOOM_SETTLE);
            this.zoom_settle = Some(cx.spawn(async move |this, cx| {
                timer.await;
                let _ = this.update(cx, |this, cx| {
                    this.zoom_settle = None;
                    cx.notify();
                });
            }));
        })
        .detach();
        canvas_kit::remember(
            &surface,
            entry.clone(),
            workspace.clone(),
            Some(Opening::Fit),
            cx,
        );
        let owner = cx.entity().downgrade();
        let viewport_button = cx.new(|cx| ViewportButton::new(owner, source.clone(), cx));
        // Files of another machine land after the revision naming them: the
        // pages and pictures made before are made again once all have.
        let tracked = folder
            .as_deref()
            .and_then(|folder| Mirror::track(cx, folder))
            .map(|tracked| {
                let mut made = 0;
                let watch = cx.observe(&tracked, move |this: &mut Self, tracked, cx| {
                    let tracked = tracked.read(cx);
                    if tracked.ready && tracked.landed != made {
                        made = tracked.landed;
                        this.live = None;
                        this.hover = None;
                        this.thumbnails.clear();
                        for detail in std::mem::take(&mut this.details).into_values() {
                            if let Some(preview) = detail.preview {
                                cx.drop_image(preview.image, None);
                            }
                        }
                    }
                    cx.notify();
                });
                (tracked, watch)
            });
        Self {
            entry,
            source,
            folder,
            root,
            focus: cx.focus_handle(),
            open: None,
            last_open: None,
            document,
            surface,
            viewport_button,
            hover: None,
            available: size(px(0.), px(0.)),
            thumbnails: HashMap::new(),
            details: HashMap::new(),
            zoom_settle: None,
            loading: None,
            printing: None,
            live: None,
            magnified: None,
            menu: ContextMenu::default(),
            tool: Tool::Select,
            space: false,
            pan_from: None,
            error: None,
            grid: surface::Grid::default(),
            surface_events: None,
            _tracked: tracked,
        }
    }

    fn expand(&mut self, id: String, window: &mut Window, cx: &mut Context<Self>) {
        self.last_open = Some(id.clone());
        self.open = Some(id);
        self.hover = None;
        self.loading = None;
        window.focus(&self.focus, cx);
        cx.notify();
    }

    /// Put the canvas's name field over artboard `id`'s title.
    fn rename_artboard(&mut self, id: String, window: &mut Window, cx: &mut Context<Self>) {
        self.surface
            .update(cx, |surface, cx| surface.edit_name(id, window, cx));
    }

    /// Artboard `id`'s menu, at the window point `at`.
    fn artboard_menu(
        &mut self,
        id: String,
        at: gpui::Point<gpui::Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(title) = self
            .source
            .read(cx)
            .artboards
            .iter()
            .find(|artboard| artboard.id == id)
            .map(|artboard| artboard.title.clone())
        else {
            return;
        };
        let key = DesignMenu::Artboard(id.clone());
        let folder = self.folder.as_ref().map(|folder| folder.join(&id));
        let pictured = self.preview_of(&id, cx).is_some();
        let (expanded, browsed, renamed, copied) = (id.clone(), id.clone(), id.clone(), id.clone());
        let (clipped, duplicated) = (id.clone(), id.clone());
        let mut rows: Vec<(Item, Act<Self>)> = vec![
            menu::row(
                Item::action("Expand").with_icon(icons::arrows::Maximize2),
                move |this: &mut Self, window, cx| this.expand(expanded.clone(), window, cx),
            ),
            menu::row(
                Item::action("Open in browser").with_icon(icons::arrows::ExternalLink),
                move |this: &mut Self, _, cx| {
                    if let Some(url) = this.page_url(&browsed, cx) {
                        cx.open_url(&url);
                    }
                },
            ),
        ];
        rows.extend(
            folder
                .filter(|folder| Mirror::remote(cx, folder).is_none())
                .into_iter()
                .flat_map(menu::on_disk::<Self>),
        );
        rows.extend([
            menu::row(Item::Separator, |_: &mut Self, _, _| {}),
            menu::row(
                Item::action("Rename").with_icon(icons::text::SquarePen),
                move |this: &mut Self, window, cx| {
                    this.rename_artboard(renamed.clone(), window, cx)
                },
            ),
            menu::row(
                Item::action("Copy").with_shortcut_in(&keys::Copy, CANVAS, window, cx),
                move |this: &mut Self, _, cx| {
                    this.surface.update(cx, |surface, cx| {
                        surface.update_editor(cx, |editor| {
                            editor.set_selection(vec![clipped.clone()])
                        });
                        surface.copy(cx);
                    })
                },
            ),
            menu::row(
                Item::action("Duplicate").with_shortcut_in(&keys::Duplicate, CANVAS, window, cx),
                move |this: &mut Self, _, cx| {
                    this.surface.update(cx, |surface, cx| {
                        surface.update_editor(cx, |editor| {
                            editor.set_selection(vec![duplicated.clone()]);
                            editor.duplicate();
                        })
                    })
                },
            ),
            menu::row(
                Item::action("Copy as image")
                    .with_icon(icons::files::Image)
                    .disabled(!pictured),
                move |this: &mut Self, _, cx| this.copy_image(&copied, cx),
            ),
            self.export_menu(Some(id.clone())),
            menu::row(Item::Separator, |_: &mut Self, _, _| {}),
            menu::row(
                Item::action("Delete").with_icon(icons::files::Trash),
                move |this: &mut Self, window, cx| {
                    let (entry, id, title) = (this.entry.clone(), id.clone(), title.clone());
                    this.defer_window(window, cx, move |root, window, cx| {
                        root.ask_delete_artboard(entry, id, title, window, cx)
                    });
                },
            ),
        ]);
        self.toggle_menu(key, Place::At(at), |_, _, _| rows, window, cx);
    }

    /// The whole design's menu, at the window point `at`.
    fn design_menu(
        &mut self,
        at: gpui::Point<gpui::Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let zoom = |zoom| {
            move |this: &mut Self, window: &mut Window, cx: &mut Context<Self>| {
                this.zoom(zoom, window, cx)
            }
        };
        let rows: Vec<(Item, Act<Self>)> = vec![
            menu::row(
                Item::action("New artboard").with_icon(icons::math::Plus),
                |this: &mut Self, window, cx| this.new_artboard(window, cx),
            ),
            menu::row(
                Item::action("Paste").with_shortcut_in(&keys::Paste, CANVAS, window, cx),
                |this: &mut Self, _, cx| this.surface.update(cx, Surface::paste),
            ),
            menu::row(Item::Separator, |_: &mut Self, _, _| {}),
            menu::row(
                Item::action("Zoom to fit").with_shortcut_in(&keys::Fit, CANVAS, window, cx),
                zoom(Zoom::Fit),
            ),
            menu::row(
                Item::action("Actual size").with_shortcut_in(&keys::ResetZoom, CANVAS, window, cx),
                zoom(Zoom::To(1.)),
            ),
            menu::row(Item::Separator, |_: &mut Self, _, _| {}),
            self.export_menu(None),
        ];
        self.toggle_menu(
            DesignMenu::Design,
            Place::At(at),
            |_, _, _| rows,
            window,
            cx,
        );
    }

    /// The Export submenu over the design, or its artboard `artboard` alone.
    fn export_menu(&self, artboard: Option<String>) -> (Item, Act<Self>) {
        export_rows(
            self.entry.clone(),
            artboard,
            Some(|this: &mut Self, _, artboard, format, window, cx| {
                this.export_rendered(artboard, format, window, cx)
            }),
            |this: &mut Self, entry, artboard, package, window, cx| {
                this.defer_window(window, cx, move |root, window, cx| {
                    root.export_design(entry, artboard, package, window, cx)
                });
            },
        )
    }

    /// The sharpest picture of artboard `id` on hand: its detail, or its
    /// thumbnail.
    fn preview_of(&self, id: &str, cx: &App) -> Option<&Preview> {
        let record = self.source.read(cx);
        let artboard = record.artboards.iter().find(|artboard| artboard.id == id)?;
        let key = Revision::new(artboard, record.viewport)?;
        self.details
            .get(&key)
            .and_then(|detail| detail.preview.as_ref())
            .or_else(|| self.thumbnails.get(&key)?.as_ref().ok())
    }

    /// Put artboard `id`'s picture on the clipboard as a PNG.
    fn copy_image(&self, id: &str, cx: &mut App) {
        let Some(bytes) = self
            .preview_of(id, cx)
            .and_then(|preview| preview.image.png().ok())
        else {
            return;
        };
        let image = gpui::Image::from_bytes(gpui::ImageFormat::Png, bytes);
        cx.write_to_clipboard(gpui::ClipboardItem::new_image(&image));
    }

    /// The URL of artboard `id`'s page.
    pub(super) fn page_url(&self, id: &str, cx: &App) -> Option<String> {
        let folder = self.folder.clone()?;
        let artboard = self
            .source
            .read(cx)
            .artboards
            .iter()
            .find(|artboard| artboard.id == id)?;
        Some(
            Source::try_from(artboard.path())
                .ok()?
                .resolve(&folder)
                .ok()?
                .url,
        )
    }

    /// Write the design — or its artboard `artboard` alone — rendered as
    /// `format` where the person picks: each artboard at the design's
    /// viewport, its whole length, in row-then-column order. A PDF is one
    /// file, an artboard a page; PNGs are one file per artboard, named by
    /// title in a folder picked where there is more than one. A failure is
    /// said in the window's error dialog.
    pub(crate) fn export_rendered(
        &mut self,
        artboard: Option<String>,
        format: Rendered,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.printing.is_some() {
            return;
        }
        let record = self.source.read(cx).clone();
        let Some(folder) = self.folder.clone() else {
            return;
        };
        let mut boards: Vec<(Cell, Artboard)> = record
            .cells()
            .into_iter()
            .zip(record.artboards.iter().cloned())
            .filter(|(_, board)| artboard.as_ref().is_none_or(|id| board.id == *id))
            .collect();
        boards.sort_by_key(|(cell, _)| (cell.row, cell.column));
        let title = match (format, &boards[..]) {
            (Rendered::Png, [(_, board)]) => board.title.clone(),
            (Rendered::Pdf, [(_, board), ..]) if artboard.is_some() => board.title.clone(),
            _ => record.label().to_owned(),
        };
        let (extension, what) = match format {
            Rendered::Png => ("png", "PNG"),
            Rendered::Pdf => ("pdf", "PDF"),
        };
        let into_folder = matches!(format, Rendered::Png) && boards.len() > 1;
        let file = (!into_folder).then(|| {
            let name = format!("{}.{extension}", text::file_name(&title));
            cx.prompt_for_new_path(&folder, Some(&name))
        });
        let directory = into_folder.then(|| {
            cx.prompt_for_paths(PathPromptOptions {
                files: false,
                directories: true,
                multiple: false,
                prompt: Some("Export".into()),
            })
        });
        let viewport = record.viewport;
        cx.spawn_in(window, async move |this, cx| {
            let to = match (file, directory) {
                (Some(file), _) => file.await.ok().and_then(Result::ok).flatten(),
                (_, Some(directory)) => directory
                    .await
                    .ok()
                    .and_then(Result::ok)
                    .flatten()
                    .and_then(|picked| picked.into_iter().next()),
                _ => None,
            };
            let Some(to) = to else {
                return;
            };
            let mut rendered = Vec::new();
            let mut failed = None;
            for (_, board) in boards {
                let page = async {
                    let live = this
                        .update_in(cx, |this, window, cx| {
                            let live = preview::open(&folder, &board, viewport, false, window, cx)?;
                            this.printing = Some(Printing {
                                _redraw: cx.observe(&live.browser, |_, _, cx| cx.notify()),
                                browser: live.browser.clone(),
                            });
                            cx.notify();
                            Ok::<_, String>(live)
                        })
                        .map_err(|error| error.to_string())??;
                    live.ready(cx).await?;
                    match format {
                        Rendered::Pdf => live
                            .browser
                            .read_with(cx, |page, cx| page.pdf(cx))
                            .await
                            .map_err(|error| format!("{error:#}")),
                        Rendered::Png => live
                            .preview(viewport, u32::MAX, cx)
                            .await?
                            .image
                            .png()
                            .map_err(|error| error.to_string()),
                    }
                };
                match page.await {
                    Ok(bytes) => rendered.push((board.title, bytes)),
                    Err(error) => {
                        failed = Some(format!("{}: {error}", board.title));
                        break;
                    }
                }
            }
            let _ = this.update(cx, |this, cx| {
                this.printing = None;
                cx.notify();
            });
            let result = match failed {
                Some(error) => Err(anyhow::anyhow!(error)),
                None => {
                    cx.background_executor()
                        .spawn(async move {
                            match format {
                                Rendered::Pdf => {
                                    let pages = rendered.into_iter().map(|(_, page)| page);
                                    let pdf = artifact::design::pdf::join(pages.collect())?;
                                    artifact::fs::save(&to, &pdf)?;
                                }
                                Rendered::Png if into_folder => {
                                    let mut taken = HashSet::new();
                                    for (title, png) in rendered {
                                        let stem = text::file_name(&title);
                                        let name = (1..)
                                            .map(|n| match n {
                                                1 => format!("{stem}.png"),
                                                n => format!("{stem} {n}.png"),
                                            })
                                            .find(|name| taken.insert(name.clone()))
                                            .unwrap_or_default();
                                        artifact::fs::save(&to.join(name), &png)?;
                                    }
                                }
                                Rendered::Png => {
                                    if let Some((_, png)) = rendered.into_iter().next() {
                                        artifact::fs::save(&to, &png)?;
                                    }
                                }
                            }
                            anyhow::Ok(())
                        })
                        .await
                }
            };
            if let Err(error) = result {
                let _ = this.update_in(cx, |this, window, cx| {
                    this.defer_window(window, cx, move |root, window, cx| {
                        root.show_error(
                            format!("Cannot export {what}"),
                            format!("{error:#}"),
                            window,
                            cx,
                        )
                    });
                });
            }
        })
        .detach();
    }

    /// Add an empty artboard after the last.
    fn new_artboard(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let title = format!("Artboard {}", self.source.read(cx).artboards.len() + 1);
        self.defer_edit(
            window,
            cx,
            move |workspace, entry, cx| workspace.add_design_artboard(entry, &title, cx),
            |_, _, _| {},
        );
    }

    pub(crate) fn open_browser(&self) -> Option<Entity<WebView>> {
        self.live
            .as_ref()
            .and_then(|(_, live)| live.as_ref().ok())
            .map(|live| live.browser.clone())
    }

    #[cfg(not(target_os = "linux"))]
    pub(crate) fn live_artboard(
        &self,
        artboard: &str,
        viewport: Viewport,
        cx: &App,
    ) -> Option<LiveArtboard> {
        let (held, live) = self.live.as_ref()?;
        let artboard = self
            .source
            .read(cx)
            .artboards
            .iter()
            .find(|held| held.id == artboard)?;
        (Some(held) == Revision::new(artboard, viewport).as_ref())
            .then_some(live.as_ref().ok()?)
            .cloned()
    }

    /// How large an open artboard's page is drawn against its own pixels
    /// before it is magnified.
    fn fitted_scale(&self, cx: &App) -> f32 {
        let viewport = self.source.read(cx).viewport;
        preview::fit(viewport, self.available).width.as_f32() / viewport.width as f32
    }

    /// The scale the zoom reads: the open artboard's page against its own
    /// pixels, or the canvas's zoom.
    fn scale(&self, cx: &App) -> f32 {
        match self.open_browser() {
            Some(browser) => self.fitted_scale(cx) * browser.read(cx).magnification(),
            None => self.surface.read(cx).editor().zoom(),
        }
    }

    fn active_tool(&self) -> Tool {
        if self.space { Tool::Hand } else { self.tool }
    }

    fn set_tool(&mut self, tool: Tool, cx: &mut Context<Self>) {
        if self.tool == tool {
            return;
        }
        self.tool = tool;
        cx.notify();
    }

    /// Magnifies the open artboard's page, or zooms the canvas. Fitting the
    /// artboards from an open one goes back to the canvas.
    fn zoom(&mut self, zoom: Zoom, window: &mut Window, cx: &mut Context<Self>) {
        if let Zoom::Fit = zoom
            && self.open.is_some()
        {
            self.close_artboard(window, cx);
        }
        let Some(browser) = self.open_browser() else {
            self.surface.update(cx, |surface, cx| {
                surface.update_editor(cx, |editor| match zoom {
                    Zoom::In => editor.zoom_in(),
                    Zoom::Out => editor.zoom_out(),
                    Zoom::Fit => editor.fit(),
                    Zoom::To(scale) => editor.set_zoom(scale),
                })
            });
            return;
        };
        let fitted = self.fitted_scale(cx);
        browser.update(cx, |page, cx| {
            let level = page.magnification();
            let level = match zoom {
                Zoom::In => level * MAGNIFICATION_STEP,
                Zoom::Out => level / MAGNIFICATION_STEP,
                Zoom::Fit => 1.,
                Zoom::To(scale) if fitted > 0. => scale / fitted,
                Zoom::To(_) => level,
            };
            page.set_magnification(level.clamp(1., MAX_MAGNIFICATION));
            cx.notify();
        });
        cx.notify();
    }

    fn close_artboard(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.open.take().is_none() {
            cx.propagate();
            return;
        }
        self.park();
        window.focus(&self.focus, cx);
        cx.notify();
    }

    fn defer_edit<T: 'static>(
        &self,
        window: &mut Window,
        cx: &mut Context<Self>,
        edit: impl FnOnce(&mut Workspace, &Entry, &mut Context<Workspace>) -> Task<Result<T, String>>
        + 'static,
        saved: impl FnOnce(&mut Self, T, &mut Context<Self>) + 'static,
    ) {
        let view = cx.weak_entity();
        let entry = self.entry.clone();
        self.defer_window(window, cx, move |root, _, cx| {
            let edited = root
                .workspace
                .update(cx, |workspace, cx| edit(workspace, &entry, cx));
            edited
                .answered_in_app(cx, move |result, cx| {
                    let _ = view.update(cx, |this, cx| {
                        match result {
                            Ok(value) => {
                                this.error = None;
                                saved(this, value, cx);
                            }
                            Err(error) => this.error = Some(error),
                        }
                        cx.notify();
                    });
                })
                .detach();
        });
    }

    fn advance_preview(
        &mut self,
        record: &Design,
        folder: &Path,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.loading.is_some() {
            return;
        }
        let artboards = || {
            record.artboards.iter().filter_map(|artboard| {
                Revision::new(artboard, record.viewport).map(|key| (artboard, key))
            })
        };
        if let Some((artboard, key)) =
            artboards().find(|(_, key)| !self.thumbnails.contains_key(key))
        {
            self.capture(artboard, key, record.viewport, None, folder, window, cx);
            return;
        }
        if self.zoom_settle.is_some() {
            return;
        }

        let editor = self.surface.read(cx).editor();
        let Some((x, y, width, height)) = editor.visible() else {
            return;
        };
        let visible = Bounds::new(point(x, y), size(width, height));
        let zoom = editor.zoom();
        let scale_factor = window.scale_factor();
        let visible_artboard = |id: &str| {
            editor.painted().node(id).is_some_and(|node| {
                let bounds = Bounds::new(
                    point(node.x as f32, node.y as f32),
                    size(node.width as f32, node.height as f32),
                );
                !visible.intersect(&bounds).is_empty()
            })
        };
        self.details.retain(|key, detail| {
            if visible_artboard(&key.artboard) {
                return true;
            }
            if let Some(preview) = detail.preview.take() {
                let _ = window.drop_image(preview.image);
            }
            false
        });
        let candidate = artboards().find_map(|(artboard, key)| {
            let thumbnail = self.thumbnails.get(&key)?.as_ref().ok()?;
            let width = thumbnail.detail_width(record.viewport, zoom, scale_factor);
            (width > thumbnail.image.size(0).width.0 as u32
                && visible_artboard(&artboard.id)
                && self
                    .details
                    .get(&key)
                    .is_none_or(|detail| width > detail.requested_width))
            .then_some((artboard, key, width))
        });
        if let Some((artboard, key, width)) = candidate {
            self.capture(
                artboard,
                key,
                record.viewport,
                Some(width),
                folder,
                window,
                cx,
            );
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn capture(
        &mut self,
        artboard: &Artboard,
        key: Revision,
        viewport: Viewport,
        detail: Option<u32>,
        folder: &Path,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match preview::open(folder, artboard, viewport, false, window, cx) {
            Ok(live) => {
                let browser = live.browser.clone();
                let captured = key.clone();
                let task = cx.spawn(async move |this, cx| {
                    let width = detail.unwrap_or_else(|| viewport.width.min(THUMBNAIL_WIDTH));
                    let image = live.preview(viewport, width, cx).await;
                    let _ = this.update(cx, |this, cx| {
                        if this.loading.as_ref().is_some_and(|job| job.key == captured) {
                            this.loading = None;
                            this.preview_captured(captured, detail, image, cx);
                            cx.notify();
                        }
                    });
                });
                self.loading = Some(Capture {
                    key,
                    _redraw: cx.observe(&browser, |_, _, cx| cx.notify()),
                    browser,
                    _task: task,
                });
            }
            Err(error) => {
                self.preview_captured(key, detail, Err(error), cx);
                cx.notify();
            }
        }
    }

    fn preview_captured(
        &mut self,
        key: Revision,
        detail: Option<u32>,
        image: Result<Preview, String>,
        cx: &mut App,
    ) {
        if let Some(requested_width) = detail {
            let detail = self.details.entry(key).or_insert(Detail {
                requested_width,
                preview: None,
            });
            detail.requested_width = requested_width;
            if let Ok(image) = image
                && detail
                    .preview
                    .as_ref()
                    .is_none_or(|old| image.image.size(0).width > old.image.size(0).width)
                && let Some(old) = detail.preview.replace(image)
            {
                cx.drop_image(old.image, None);
            }
        } else {
            self.thumbnails.insert(key, image);
        }
    }

    pub(crate) fn park(&mut self) {
        self.live = None;
        self.hover = None;
        self.loading = None;
    }
}

impl MenuHost for DesignView {
    type Key = DesignMenu;

    fn menu(&self) -> &ContextMenu<Self, DesignMenu> {
        &self.menu
    }

    fn menu_mut(&mut self) -> &mut ContextMenu<Self, DesignMenu> {
        &mut self.menu
    }
}

impl canvas_kit::Pans for DesignView {
    fn pan_from(&mut self) -> &mut Option<gpui::Point<gpui::Pixels>> {
        &mut self.pan_from
    }

    /// Moves what is shown with the pointer by `delta`: the open artboard's
    /// page, or the canvas.
    fn pan(&mut self, delta: gpui::Point<gpui::Pixels>, cx: &mut Context<Self>) {
        let Some(browser) = self.open_browser() else {
            self.surface.update(cx, |surface, cx| {
                surface.update_editor(cx, |editor| {
                    editor.pan_by(delta.x.as_f32(), delta.y.as_f32())
                })
            });
            return;
        };
        let scale = self.scale(cx);
        if scale <= 0. {
            return;
        }
        let script = format!(
            "scrollBy({}, {})",
            -delta.x.as_f32() / scale,
            -delta.y.as_f32() / scale
        );
        browser
            .read(cx)
            .eval::<serde_json::Value>(&script, PAN_EVAL, cx)
            .detach();
    }
}

impl InWindow for DesignView {
    fn root(&self) -> &WeakEntity<Cydonia> {
        &self.root
    }
}

impl Focusable for DesignView {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl Render for DesignView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.watch_surface(window, cx);
        if !self.source.read(cx).revisions_loaded {
            let entry = self.entry.clone();
            self.defer_window(window, cx, move |root, _, cx| {
                root.workspace
                    .update(cx, |workspace, cx| workspace.load_design(&entry, cx));
            });
        }
        let record = self.source.read(cx).clone();
        let theme = Theme::of(cx).clone();
        let folder = self.folder.clone();
        let shown_key = self
            .open
            .as_ref()
            .and_then(|id| record.artboards.iter().find(|artboard| &artboard.id == id));
        let revisions: Vec<_> = record
            .artboards
            .iter()
            .filter_map(|artboard| Revision::new(artboard, record.viewport))
            .collect();
        self.thumbnails.retain(|key, _| revisions.contains(key));
        self.details.retain(|key, detail| {
            if revisions.contains(key) {
                return true;
            }
            if let Some(preview) = detail.preview.take() {
                let _ = window.drop_image(preview.image);
            }
            false
        });
        if self
            .loading
            .as_ref()
            .is_some_and(|job| !revisions.contains(&job.key))
        {
            self.loading = None;
        }
        if self.open.is_some() && shown_key.is_none() {
            self.open = None;
            self.live = None;
        }
        let owner = cx.entity().downgrade();
        let measure = gpui::canvas(
            |bounds, _, _| bounds.size,
            move |_, size, window, cx| {
                window.defer(cx, move |_, cx| {
                    let _ = owner.update(cx, |this, cx| {
                        if this.available != size {
                            this.available = size;
                            cx.notify();
                        }
                    });
                });
            },
        )
        .absolute()
        .inset_0();
        let body = if let Some(artboard) = shown_key {
            let key = Revision::new(artboard, record.viewport);
            if let Some(key) = key
                && self.live.as_ref().is_none_or(|(held, _)| held != &key)
            {
                let opened = folder
                    .as_deref()
                    .ok_or_else(|| "Design directory unavailable".into())
                    .and_then(|folder| {
                        preview::open(folder, artboard, record.viewport, true, window, cx)
                    });
                self.magnified = opened.as_ref().ok().map(|live| {
                    cx.subscribe(&live.browser, |_, _, event: &WebViewEvent, cx| {
                        if let WebViewEvent::Magnified = event {
                            cx.notify();
                        }
                    })
                });
                self.live = Some((key, opened));
            }
            if artboard.revision.is_none() {
                self.live = None;
            }
            match self.live.as_ref().map(|(_, live)| live) {
                Some(Ok(live)) => {
                    let browser = live.browser.clone();
                    let fit = preview::fit(record.viewport, self.available);
                    let review = div()
                        .border_1()
                        .border_color(theme.border)
                        .child(div().w(fit.width).h(fit.height).child(browser));
                    div()
                        .size_full()
                        .flex()
                        .items_center()
                        .justify_center()
                        .child(review)
                        .into_any_element()
                }
                preview => div()
                    .p(px(GUTTER))
                    .text_style(TextStyle::Callout)
                    .child(match preview {
                        Some(Err(error)) => error.clone(),
                        _ => "Waiting for index.html".into(),
                    })
                    .into_any_element(),
            }
        } else {
            if let Some(folder) = &folder {
                self.advance_preview(&record, folder, window, cx);
            }
            self.canvas(&record, cx)
        };
        div()
            .size_full()
            .min_h_0()
            .flex()
            .flex_col()
            .track_focus(&self.focus)
            .key_context(CONTEXT)
            .on_action(cx.listener(|this, _: &Back, window, cx| this.close_artboard(window, cx)))
            .on_action(
                cx.listener(|this, _: &keys::ZoomIn, window, cx| this.zoom(Zoom::In, window, cx)),
            )
            .on_action(
                cx.listener(|this, _: &keys::ZoomOut, window, cx| this.zoom(Zoom::Out, window, cx)),
            )
            .on_action(
                cx.listener(|this, _: &keys::Fit, window, cx| this.zoom(Zoom::Fit, window, cx)),
            )
            .on_action(cx.listener(|this, _: &keys::ResetZoom, window, cx| {
                this.zoom(Zoom::To(1.), window, cx)
            }))
            .on_action(cx.listener(|this, _: &SelectTool, _, cx| this.set_tool(Tool::Select, cx)))
            .on_action(cx.listener(|this, _: &HandTool, _, cx| this.set_tool(Tool::Hand, cx)))
            .on_key_down(cx.listener(|this, event: &gpui::KeyDownEvent, window, cx| {
                if event.keystroke.key == "space" && !this.space && this.focus.is_focused(window) {
                    this.space = true;
                    cx.notify();
                }
            }))
            .on_key_up(cx.listener(|this, event: &gpui::KeyUpEvent, _, cx| {
                if event.keystroke.key == "space" && this.space {
                    this.space = false;
                    this.pan_from = None;
                    cx.notify();
                }
            }))
            .children(self.error.as_ref().map(|error| {
                div()
                    .px(px(GUTTER))
                    .text_color(theme.danger)
                    .child(error.clone())
            }))
            .child(
                div()
                    .relative()
                    .flex_1()
                    .min_h_0()
                    .overflow_hidden()
                    .child(measure)
                    .child(body)
                    .children(
                        (self.active_tool() == Tool::Hand)
                            .then(|| canvas_kit::hand("design-hand", self.pan_from.is_some(), cx)),
                    )
                    .child(self.view_switch(cx))
                    .child(self.dock(cx))
                    .child(self.corner(window, cx))
                    .children(
                        self.menu()
                            .key()
                            .filter(|key| {
                                matches!(key, DesignMenu::Artboard(_) | DesignMenu::Design)
                            })
                            .cloned()
                            .and_then(|key| {
                                self.menu_here(&key, "design-surface-menu", window, cx)
                            }),
                    )
                    .children(
                        self.loading
                            .as_ref()
                            .map(|job| preview::host(job.browser.clone())),
                    )
                    .children(
                        self.printing
                            .as_ref()
                            .map(|job| preview::host(job.browser.clone())),
                    ),
            )
    }
}

#[cfg(test)]
#[path = "../../../tests/unit/design_bindings.rs"]
mod tests;

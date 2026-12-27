use crate::{
    model::{
        host::Answered as _,
        media::Png,
        mirror::{Mirror, Tracked},
        previews::{Previews, Saved, Slot, WIDTH},
        workspace::{Entry, Workspace},
    },
    view::{
        design::{
            note::NoteField,
            preview::{LiveArtboard, Preview, Revision, Widths},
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
    design::{
        Artboard, Design,
        pptx::{self, Slide},
    },
    web::Viewport,
};
use bezel::{
    gpui::{
        self, App, Bounds, Context, Entity, FocusHandle, Focusable, KeyBinding, PathPromptOptions,
        Render, RenderImage, Size, Subscription, Task, WeakEntity, Window, actions, div, point,
        prelude::*, px, size,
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
    sync::Arc,
    time::Duration,
};

mod note;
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
/// How far past the view's edges artboards have their pictures read, as a
/// share of its size.
const NEAR: f32 = 0.5;
const PAN_EVAL: Duration = Duration::from_secs(1);

actions!(
    design_view,
    [Back, SelectTool, HandTool, PreviousArtboard, NextArtboard]
);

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
        KeyBinding::new("left", PreviousArtboard, predicate),
        KeyBinding::new("right", NextArtboard, predicate),
    ]
}

pub(crate) struct DesignView {
    pub(crate) entry: Entry,
    source: Entity<Design>,
    /// The design's directory, on its project's machine.
    folder: Option<PathBuf>,
    root: WeakEntity<Cydonia>,
    workspace: Entity<Workspace>,
    focus: FocusHandle,
    open: Option<String>,
    /// The artboard opened last, which the one-artboard view goes back to.
    last_open: Option<String>,
    document: Entity<Document>,
    surface: Entity<Surface>,
    viewport_button: Entity<ViewportButton>,
    /// The open slide's speaker note.
    note: Option<Entity<NoteField>>,
    hover: Option<(Revision, LiveArtboard, Subscription)>,
    available: Size<gpui::Pixels>,
    /// The pictures of the artboards on screen and near it.
    pictures: HashMap<Revision, Picture>,
    /// Why an artboard's page has no picture.
    failed: HashMap<Revision, String>,
    /// The pictures rendered and not yet written.
    saving: HashSet<Revision>,
    /// The artboards to be rendered again over the picture kept of them.
    reloading: HashSet<Revision>,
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
    tracked: Option<(Entity<Tracked>, Subscription)>,
    /// What names the content of each artboard's files, by its id, for a
    /// design on another machine: only those whose files have all landed.
    landed: HashMap<String, String>,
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
    /// One PowerPoint file, an artboard a slide.
    Pptx,
}

impl Rendered {
    /// What a design at `viewport` is rendered to. A presentation's slides
    /// are all one size, so only a design of a fixed height is one.
    pub(crate) fn offered(viewport: Viewport) -> &'static [Self] {
        match viewport.is_fixed() {
            true => &[Self::Png, Self::Pdf, Self::Pptx],
            false => &[Self::Png, Self::Pdf],
        }
    }

    pub(crate) fn name(self) -> &'static str {
        match self {
            Self::Png => "PNG",
            Self::Pdf => "PDF",
            Self::Pptx => "PowerPoint",
        }
    }

    fn extension(self) -> &'static str {
        match self {
            Self::Png => "png",
            Self::Pdf => "pdf",
            Self::Pptx => "pptx",
        }
    }
}

/// An artboard's page, rendered for an export.
enum Page {
    /// Its PNG or PDF.
    File(Vec<u8>),
    Slide(Slide),
}

/// An artboard's picture as it is drawn.
struct Picture {
    /// The width last asked for, which the picture may be narrower than.
    asked: u32,
    /// `None` until the first is read.
    image: Option<Arc<RenderImage>>,
    /// Whether the image is of the artboard before its files last changed.
    stale: bool,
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
        let tracked = folder
            .as_deref()
            .and_then(|folder| Mirror::track(cx, folder))
            .map(|tracked| {
                let watch = cx.observe(&tracked, |this: &mut Self, _, cx| {
                    this.read_landed(cx);
                    cx.notify();
                });
                (tracked, watch)
            });
        cx.observe(&source, |this: &mut Self, _, cx| this.read_landed(cx))
            .detach();
        cx.on_release(|this: &mut Self, cx| {
            for image in this.pictures.drain().filter_map(|(_, held)| held.image) {
                cx.drop_image(image, None);
            }
        })
        .detach();
        cx.global_mut::<Previews>().load();
        let mut view = Self {
            entry,
            source,
            folder,
            root,
            workspace,
            focus: cx.focus_handle(),
            open: None,
            last_open: None,
            document,
            surface,
            viewport_button,
            note: None,
            hover: None,
            available: size(px(0.), px(0.)),
            pictures: HashMap::new(),
            failed: HashMap::new(),
            saving: HashSet::new(),
            reloading: HashSet::new(),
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
            tracked,
            landed: HashMap::new(),
        };
        view.read_landed(cx);
        view
    }

    /// Read what names the content of each artboard's files, for a design on
    /// another machine. One whose files are landing keeps its last.
    fn read_landed(&mut self, cx: &App) {
        let (Some(_), Some(folder)) = (&self.tracked, &self.folder) else {
            return;
        };
        for artboard in &self.source.read(cx).artboards {
            if let Some(version) = Mirror::version(cx, &folder.join(&artboard.id)) {
                self.landed.insert(artboard.id.clone(), version);
            }
        }
    }

    /// `artboard` as its files are now; `None` where it has no page, or its
    /// files have not landed.
    fn revision(&self, artboard: &Artboard, viewport: Viewport) -> Option<Revision> {
        let reported = artboard.revision.as_ref()?;
        let version = match self.tracked {
            Some(_) => self.landed.get(&artboard.id)?,
            None => reported,
        };
        Some(Revision::new(artboard, version.clone(), viewport))
    }

    /// The picture kept of `key`, as it is or as it was before its files
    /// last changed.
    fn kept<'a>(&self, key: &Revision, cx: &'a App) -> Option<&'a Saved> {
        let slot = key.slot(self.folder.as_deref()?);
        cx.global::<Previews>().saved(&slot)
    }

    /// The picture kept of `key` as its files are now.
    fn saved<'a>(&self, key: &Revision, cx: &'a App) -> Option<&'a Saved> {
        self.kept(key, cx)
            .filter(|saved| saved.revision == key.version)
    }

    fn expand(&mut self, id: String, window: &mut Window, cx: &mut Context<Self>) {
        self.last_open = Some(id.clone());
        self.open = Some(id);
        self.hover = None;
        self.loading = None;
        window.focus(&self.focus, cx);
        cx.notify();
    }

    /// Open the artboard `by` places after the open one, in order.
    pub(super) fn step(&mut self, by: isize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(open) = self.open.as_deref() else {
            cx.propagate();
            return;
        };
        let record = self.source.read(cx);
        let order = record.in_order();
        let next = order
            .iter()
            .position(|artboard| artboard.id == open)
            .and_then(|at| order.get(at.checked_add_signed(by)?))
            .map(|artboard| artboard.id.clone());
        if let Some(id) = next {
            self.expand(id, window, cx);
        }
    }

    /// The speaker note of the artboard open, where it is a slide.
    fn open_note(&mut self, record: &Design, cx: &mut Context<Self>) -> Option<Entity<NoteField>> {
        let shown = self
            .open
            .as_ref()
            .filter(|_| record.viewport.is_slide())
            .and_then(|id| record.artboards.iter().find(|artboard| &artboard.id == id));
        let Some(artboard) = shown else {
            self.note = None;
            return None;
        };
        if let Some(held) = &self.note
            && held.read(cx).artboard == artboard.id
        {
            return Some(held.clone());
        }
        let (entry, source, workspace) = (
            self.entry.clone(),
            self.source.clone(),
            self.workspace.clone(),
        );
        self.note
            .insert(cx.new(|cx| NoteField::new(entry, artboard, source, workspace, cx)))
            .clone()
            .into()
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
        let revision = self.revision_of(&id, cx);
        let pictured = revision
            .as_ref()
            .is_some_and(|key| self.saved(key, cx).is_some());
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
            menu::row(
                Item::action("Reload preview")
                    .with_icon(icons::arrows::RefreshCw)
                    .disabled(revision.is_none()),
                move |this: &mut Self, _, cx| {
                    if let Some(key) = revision.clone() {
                        this.failed.remove(&key);
                        this.error = None;
                        this.reloading.insert(key);
                        cx.notify();
                    }
                },
            ),
            self.export_menu(Some(id.clone()), cx),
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
            self.export_menu(None, cx),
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
    fn export_menu(&self, artboard: Option<String>, cx: &App) -> (Item, Act<Self>) {
        export_rows(
            self.entry.clone(),
            artboard,
            Some((
                self.viewport(cx),
                |this: &mut Self, _, artboard, format, window, cx| {
                    this.export_rendered(artboard, format, window, cx)
                },
            )),
            |this: &mut Self, entry, artboard, package, window, cx| {
                this.defer_window(window, cx, move |root, window, cx| {
                    root.export_design(entry, artboard, package, window, cx)
                });
            },
        )
    }

    pub(crate) fn viewport(&self, cx: &App) -> Viewport {
        self.source.read(cx).viewport
    }

    /// Artboard `id` as its files are now.
    fn revision_of(&self, id: &str, cx: &App) -> Option<Revision> {
        let record = self.source.read(cx);
        let artboard = record.artboards.iter().find(|artboard| artboard.id == id)?;
        self.revision(artboard, record.viewport)
    }

    /// Put artboard `id`'s picture on the clipboard as a PNG: the one drawn
    /// where it is the sharper, or the one kept.
    fn copy_image(&self, id: &str, cx: &mut Context<Self>) {
        let Some(key) = self.revision_of(id, cx) else {
            return;
        };
        let Some((slot, saved)) = self
            .folder
            .as_deref()
            .map(|folder| key.slot(folder))
            .zip(self.saved(&key, cx).cloned())
        else {
            return;
        };
        let kept = Widths {
            viewport: self.source.read(cx).viewport,
            height: saved.height,
        }
        .kept();
        let drawn = self
            .pictures
            .get(&key)
            .filter(|held| !held.stale)
            .and_then(|held| held.image.clone())
            .filter(|image| image.size(0).width.0 as u32 > kept);
        let path = cx.global::<Previews>().path(&slot, &saved);
        let read = cx.background_spawn(async move {
            match drawn {
                Some(image) => image.png().ok(),
                None => std::fs::read(path).ok(),
            }
        });
        cx.spawn(async move |_, cx| {
            if let Some(bytes) = read.await {
                let image = gpui::Image::from_bytes(gpui::ImageFormat::Png, bytes);
                cx.update(|cx| cx.write_to_clipboard(gpui::ClipboardItem::new_image(&image)));
            }
        })
        .detach();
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
    /// file, an artboard a page, and a PowerPoint file an artboard a slide,
    /// with its speaker note; PNGs are one file per artboard, named by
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
        let boards: Vec<Artboard> = record
            .in_order()
            .into_iter()
            .filter(|board| artboard.as_ref().is_none_or(|id| board.id == *id))
            .cloned()
            .collect();
        let title = match (format, &boards[..]) {
            (Rendered::Png, [board]) => board.title.clone(),
            (Rendered::Pdf | Rendered::Pptx, [board, ..]) if artboard.is_some() => {
                board.title.clone()
            }
            _ => record.label().to_owned(),
        };
        let into_folder = matches!(format, Rendered::Png) && boards.len() > 1;
        let file = (!into_folder).then(|| {
            let name = format!("{}.{}", text::file_name(&title), format.extension());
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
            for board in boards {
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
                            .map(Page::File)
                            .map_err(|error| format!("{error:#}")),
                        Rendered::Png => live
                            .preview(viewport, u32::MAX, cx)
                            .await?
                            .image
                            .png()
                            .map(Page::File)
                            .map_err(|error| error.to_string()),
                        Rendered::Pptx => {
                            let (texts, picture) = live.lifted(viewport, cx).await?;
                            Ok(Page::Slide(Slide {
                                title: board.title.clone(),
                                picture,
                                texts,
                                note: board.note.clone(),
                            }))
                        }
                    }
                };
                match page.await {
                    Ok(page) => rendered.push((board.title, page)),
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
                            let (mut files, mut slides) = (Vec::new(), Vec::new());
                            for (title, page) in rendered {
                                match page {
                                    Page::File(bytes) => files.push((title, bytes)),
                                    Page::Slide(slide) => slides.push(slide),
                                }
                            }
                            match format {
                                Rendered::Pdf => {
                                    let pages = files.into_iter().map(|(_, page)| page);
                                    let pdf = artifact::design::pdf::join(pages.collect())?;
                                    artifact::fs::save(&to, &pdf)?;
                                }
                                Rendered::Pptx => {
                                    artifact::fs::save(&to, &pptx::write(viewport, &slides)?)?;
                                }
                                Rendered::Png if into_folder => {
                                    let mut taken = HashSet::new();
                                    for (title, png) in files {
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
                                    if let Some((_, png)) = files.into_iter().next() {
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
                            format!("Cannot export {}", format.name()),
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
        (Some(held) == self.revision(artboard, viewport).as_ref())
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

    /// Hold the picture of an artboard whose files changed for its revision in
    /// `revisions`, until that one has a picture of its own.
    fn carry_pictures(&mut self, revisions: &[Revision]) {
        for key in revisions {
            if self.pictures.contains_key(key) {
                continue;
            }
            let Some(old) = self
                .pictures
                .iter()
                .find(|(held, picture)| held.same_page(key) && picture.image.is_some())
                .map(|(held, _)| held.clone())
            else {
                continue;
            };
            if let Some(picture) = self.pictures.remove(&old) {
                self.pictures.insert(
                    key.clone(),
                    Picture {
                        asked: 0,
                        stale: true,
                        ..picture
                    },
                );
            }
        }
    }

    /// Let go of the picture held for `key`.
    fn forget(&mut self, key: &Revision, cx: &mut App) {
        if let Some(image) = self.pictures.remove(key).and_then(|held| held.image) {
            cx.drop_image(image, None);
        }
    }

    /// Let go of every picture whose artboard `keep` refuses.
    fn free(&mut self, window: &mut Window, keep: impl Fn(&Revision) -> bool) {
        self.pictures.retain(|key, held| {
            let kept = keep(key);
            if !kept && let Some(image) = held.image.take() {
                let _ = window.drop_image(image);
            }
            kept
        });
    }

    /// Read the pictures of the artboards on screen and near it, let go of
    /// the others, and render the next page that has none.
    fn advance_preview(
        &mut self,
        record: &Design,
        folder: &Path,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let artboards: Vec<(&Artboard, Revision)> = record
            .artboards
            .iter()
            .filter_map(|artboard| Some((artboard, self.revision(artboard, record.viewport)?)))
            .collect();
        let settled = self.zoom_settle.is_none();
        let scale_factor = window.scale_factor();
        let editor = self.surface.read(cx).editor();
        let zoom = editor.zoom();
        let view = editor
            .visible()
            .map(|(x, y, width, height)| Bounds::new(point(x, y), size(width, height)));
        let within = |area: Option<Bounds<f32>>| -> HashSet<Revision> {
            artboards
                .iter()
                .filter(|(artboard, _)| {
                    area.zip(editor.painted().node(&artboard.id))
                        .is_some_and(|(area, node)| {
                            let bounds = Bounds::new(
                                point(node.x as f32, node.y as f32),
                                size(node.width as f32, node.height as f32),
                            );
                            !area.intersect(&bounds).is_empty()
                        })
                })
                .map(|(_, key)| key.clone())
                .collect()
        };
        let visible = within(view);
        let near = within(view.map(|view| {
            let (x, y) = (view.size.width * NEAR, view.size.height * NEAR);
            Bounds::new(
                point(view.origin.x - x, view.origin.y - y),
                size(view.size.width + 2. * x, view.size.height + 2. * y),
            )
        }));
        if settled {
            self.free(window, |key| near.contains(key));
        }

        let mut sharper = None;
        for (artboard, key) in artboards.iter().filter(|(_, key)| near.contains(key)) {
            let Some(height) = self.saved(key, cx).map(|saved| saved.height) else {
                continue;
            };
            let widths = Widths {
                viewport: record.viewport,
                height,
            };
            let (drawn, kept) = (widths.drawn(zoom, scale_factor), widths.kept());
            let wanted = drawn.min(kept);
            let read = match self.pictures.get(key) {
                None => true,
                Some(held) => settled && (held.asked < wanted || held.asked / 2 > drawn),
            };
            if read {
                self.read_picture(key.clone(), key.slot(folder), wanted, cx);
            } else if settled
                && drawn > kept
                && sharper.is_none()
                && visible.contains(key)
                && self
                    .pictures
                    .get(key)
                    .is_some_and(|held| held.image.is_some() && !held.stale && held.asked < drawn)
            {
                sharper = Some((*artboard, key.clone(), drawn));
            }
        }

        if self.loading.is_some() {
            return;
        }
        let missing = |key: &Revision| {
            !self.saving.contains(key)
                && !self.failed.contains_key(key)
                && (self.reloading.contains(key) || self.saved(key, cx).is_none())
        };
        let next = artboards
            .iter()
            .filter(|(_, key)| missing(key))
            .min_by_key(|(_, key)| !visible.contains(key))
            .map(|(artboard, key)| (*artboard, key.clone(), None))
            .or_else(|| sharper.map(|(artboard, key, width)| (artboard, key, Some(width))));
        if let Some((artboard, key, detail)) = next {
            self.capture(artboard, key, record.viewport, detail, folder, window, cx);
        }
    }

    /// Read the picture kept of `key` at `width`, and draw it in place of the
    /// one held.
    fn read_picture(&mut self, key: Revision, slot: Slot, width: u32, cx: &mut Context<Self>) {
        self.pictures
            .entry(key.clone())
            .or_insert(Picture {
                asked: width,
                image: None,
                stale: false,
            })
            .asked = width;
        let read = Previews::read(cx, slot, width);
        cx.spawn(async move |this, cx| {
            let image = read.await;
            let _ = this.update(cx, |this, cx| {
                match image {
                    Some(image) => this.hold(&key, width, image, cx),
                    None => this.forget(&key, cx),
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// Draw `image` for `key` where it is still wanted at the `asked` width.
    fn hold(&mut self, key: &Revision, asked: u32, image: Arc<RenderImage>, cx: &mut App) {
        if let Some(held) = self.pictures.get_mut(key)
            && held.asked == asked
        {
            held.stale = false;
            if let Some(old) = held.image.replace(image) {
                cx.drop_image(old, None);
            }
        }
    }

    /// Render `artboard`'s page: to the picture kept of it, or `detail` wide
    /// for what is drawn alone.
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
                    let width = detail.unwrap_or(WIDTH.min(viewport.width));
                    let image = live.preview(viewport, width, cx).await;
                    let _ = this.update(cx, |this, cx| {
                        if this.loading.as_ref().is_some_and(|job| job.key == captured) {
                            this.loading = None;
                            this.captured(captured, detail, image, cx);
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
                self.captured(key, detail, Err(error), cx);
                cx.notify();
            }
        }
    }

    fn captured(
        &mut self,
        key: Revision,
        detail: Option<u32>,
        preview: Result<Preview, String>,
        cx: &mut Context<Self>,
    ) {
        if let Some(width) = detail {
            // One that failed is not tried again at this width.
            if let Some(held) = self.pictures.get_mut(&key) {
                held.asked = width;
            }
            if let Ok(preview) = preview {
                self.hold(&key, width, preview.image, cx);
            }
            return;
        }
        self.reloading.remove(&key);
        let (preview, folder) = match (preview, self.folder.as_deref()) {
            (Ok(preview), Some(folder)) => (preview, folder),
            (preview, _) => {
                let error = preview.err().unwrap_or_default();
                // Said over the design where the artboard still has a picture.
                if self.saved(&key, cx).is_some() {
                    self.error = Some(error.clone());
                } else {
                    self.forget(&key, cx);
                }
                self.failed.insert(key, error);
                return;
            }
        };
        let saved = Saved {
            revision: key.version.clone(),
            height: preview.height,
        };
        let pinned = self
            .source
            .read(cx)
            .artboards
            .iter()
            .filter_map(|artboard| self.revision(artboard, self.source.read(cx).viewport))
            .map(|key| key.slot(folder))
            .collect();
        let saving = Previews::save(cx, key.slot(folder), saved, preview.image, pinned);
        self.saving.insert(key.clone());
        cx.spawn(async move |this, cx| {
            let result = saving.await;
            let _ = this.update(cx, |this, cx| {
                this.saving.remove(&key);
                if let Err(error) = result {
                    this.forget(&key, cx);
                    this.failed
                        .insert(key, format!("Cannot keep the preview: {error}"));
                } else if let Some(held) = this.pictures.get_mut(&key) {
                    // A picture drawn before the page was rendered again.
                    held.asked = 0;
                }
                cx.notify();
            });
        })
        .detach();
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
            .filter_map(|artboard| self.revision(artboard, record.viewport))
            .collect();
        self.carry_pictures(&revisions);
        self.free(window, |key| revisions.contains(key));
        self.failed.retain(|key, _| revisions.contains(key));
        self.reloading.retain(|key| revisions.contains(key));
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
        let note = self.open_note(&record, cx);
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
            let key = self.revision(artboard, record.viewport);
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
            .on_action(
                cx.listener(|this, _: &PreviousArtboard, window, cx| this.step(-1, window, cx)),
            )
            .on_action(cx.listener(|this, _: &NextArtboard, window, cx| this.step(1, window, cx)))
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
            .children(note)
    }
}

#[cfg(test)]
#[path = "../../../tests/unit/design_bindings.rs"]
mod tests;

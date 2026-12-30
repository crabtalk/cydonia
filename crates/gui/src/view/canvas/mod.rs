use crate::{
    model::{
        canvas::Canvas,
        host::Answered as _,
        workspace::{Entry, Member, Opening, Workspace},
    },
    view::{
        canvas::actions::Scope,
        kit::{
            canvas::{self as canvas_kit, Zoom},
            menu::MenuHost,
            web::running::{Runs, Shown},
        },
        window::{
            reach::InWindow,
            root::{Cydonia, NewCanvas},
        },
    },
};
use artifact::kind::Kind;
use bezel::{
    gpui::{
        self, App, AppContext as _, Context, Entity, FocusHandle, Focusable, KeyBinding,
        StyleRefinement, Subscription, WeakEntity, Window, actions, div, prelude::*, px,
    },
    theme::{TextStyle, Theme, Typeset},
    ui::{
        context_menu::{ContextMenu, Place},
        input::KEY_CONTEXT,
        popover::Popup,
        widgets::{Button, Scaffolding as _},
    },
};
use canvas::{
    CanvasEditor, CanvasEvent, CanvasView as Surface, Kinds, Snap, handle,
    kind::Sizing,
    layout,
    model::{self, Node, Shape, TextMode},
};
use chrome::CanvasTool;
use std::path::PathBuf;

mod actions;
pub(crate) mod chrome;
mod embed;
mod image;
pub(crate) mod reference_picker;
mod sources;
mod transfer;
pub(crate) mod web;

/// How far the zoom stands in from the canvas's top right corner.
const GUTTER: f32 = 16.;
const CARD_WIDTH: i64 = 360;
const CARD_HEIGHT: i64 = 220;
const GROUP_WIDTH: i64 = 400;
const GROUP_HEIGHT: i64 = 280;
const GROUP_PADDING: i64 = 24;
const TEXT_SIZE: f32 = 24.;
#[derive(Clone, Copy, PartialEq)]
pub(crate) enum Menu {
    Actions,
    Context,
    Zoom,
    /// The outlines under the Shape tool.
    Shape,
}

actions!(
    canvas_tools,
    [
        SelectTool, HandTool, NoteTool, ShapeTool, ArrowTool, TextTool, FrameTool
    ]
);

/// The dock's tools by their keys, while nothing on the canvas is typed in.
pub(crate) fn bindings() -> Vec<KeyBinding> {
    let predicate = format!("{} && !{KEY_CONTEXT}", canvas::keys::idle());
    let predicate = Some(predicate.as_str());
    vec![
        KeyBinding::new("v", SelectTool, predicate),
        KeyBinding::new("h", HandTool, predicate),
        KeyBinding::new("n", NoteTool, predicate),
        KeyBinding::new("r", ShapeTool, predicate),
        KeyBinding::new("a", ArrowTool, predicate),
        KeyBinding::new("t", TextTool, predicate),
        KeyBinding::new("f", FrameTool, predicate),
        KeyBinding::new("escape", web::StopInteracting, Some(web::KEY_CONTEXT)),
    ]
}

pub(crate) struct CanvasView {
    pub(crate) canvas: Entry,
    source: Entity<Canvas>,
    root: WeakEntity<Cydonia>,
    path: PathBuf,
    pub(crate) surface: Entity<Surface>,
    menu: ContextMenu<Self, Menu>,
    at: (i64, i64),
    reference_picker: Popup<reference_picker::ReferencePicker>,
    _events: Option<Subscription>,
    exporting_image: bool,
    chrome: Entity<chrome::Chrome>,
    zoom_corner: Entity<chrome::ZoomCorner>,
    error: Option<String>,
    pages: web::Frames,
    shown: Shown,
    /// The hand is the tool: a drag anywhere pans.
    hand: bool,
    /// Where the hand's drag last was.
    pan_from: Option<gpui::Point<gpui::Pixels>>,
    /// The outline the Shape tool puts down.
    shape: Shape,
}

impl Cydonia {
    pub(crate) fn new_canvas_action(
        &mut self,
        _: &NewCanvas,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(project) = self.workspace.read(cx).active {
            self.new_canvas(project, window, cx);
        }
    }

    pub(crate) fn new_canvas(
        &mut self,
        project: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.commit(cx);
        self.select_project(project, cx);
        self.workspace
            .update(cx, |workspace, cx| workspace.create_canvas(project, cx))
            .answered_in(self, window, cx, |this, made, window, cx| match made {
                Ok(member) => this.land_member(member, window, cx),
                Err(message) => this.show_error("Cannot create canvas".into(), message, window, cx),
            })
            .detach();
    }

    pub(crate) fn open_canvas(
        &mut self,
        project: usize,
        ix: usize,
        opening: Opening,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.commit(cx);
        let Some(open) = self.workspace.read(cx).projects.get(project) else {
            return;
        };
        let Some(canvas) = open.canvases.get(ix) else {
            return;
        };
        let member = Member::new(open.id, Kind::Canvas, canvas.id.clone());
        self.enter_member(member, opening, window, cx);
    }
}

impl CanvasView {
    pub(crate) fn new(
        canvas: Entry,
        source: Entity<Canvas>,
        root: WeakEntity<Cydonia>,
        workspace: Entity<Workspace>,
        path: PathBuf,
        cx: &mut Context<Self>,
    ) -> Self {
        let document = source.read(cx).document.clone();
        let mut kinds = Kinds::new().with_root(path.clone()).with_fresh(|| Node {
            kind: model::TEXT.into(),
            width: CARD_WIDTH,
            height: 40,
            text_mode: Some(TextMode::Label),
            font_size: Some(TEXT_SIZE),
            text: Some(String::new()),
            ..Node::default()
        });
        for name in [model::TEXT, model::FILE, model::LINK, model::GROUP] {
            let mut declared = kinds.get(name).clone().handles(handle::frame);
            if name == model::TEXT {
                declared = declared.sizing(Sizing::Fixed);
            }
            kinds = kinds.with(name, declared);
        }
        let pages = web::Frames::new(path.clone());
        kinds = sources::kinds(kinds, path.clone()).with(artifact::canvas::web::KIND, pages.kind());
        let surface = cx.new(|cx| {
            Surface::for_document(document, layout::FREE, cx)
                .with_kinds(kinds)
                .with_options(canvas::Options {
                    external_drops: true,
                    min_zoom: canvas_kit::MIN_ZOOM,
                    zoom_step: canvas_kit::ZOOM_STEP,
                    ..Default::default()
                })
                .with_snap(Snap {
                    grid: Some(20),
                    guides: false,
                })
        });
        canvas_kit::remember(&surface, canvas.clone(), workspace, None, cx);
        let error = source.read(cx).error.clone();
        cx.observe(&source, |this, source, cx| {
            let source = source.read(cx);
            this.pages.retain(source.document.read(cx));
            let error = &source.error;
            if &this.error != error {
                this.error = error.clone();
                cx.notify();
            }
        })
        .detach();
        let owner = cx.entity().downgrade();
        let chrome = cx.new(|cx| chrome::Chrome::new(owner.clone(), &surface, cx));
        let zoom_corner = cx.new(|cx| chrome::ZoomCorner::new(owner, &surface, cx));
        Self {
            canvas,
            source,
            root,
            path,
            surface,
            menu: ContextMenu::default(),
            at: (0, 0),
            reference_picker: Popup::default(),
            _events: None,
            exporting_image: false,
            chrome,
            zoom_corner,
            error,
            pages,
            shown: Shown::default(),
            hand: false,
            pan_from: None,
            shape: Shape::Rect,
        }
    }

    fn add_text(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let node = self.surface.read(cx).editor().kinds().fresh(None);
        let at = (self.at.0 - node.width / 2, self.at.1 - node.height / 2);
        self.surface
            .update(cx, |surface, cx| surface.create_node(node, at, window, cx));
    }

    fn add_text_card(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.surface.update(cx, |surface, cx| {
            surface.create_node(
                Node {
                    kind: model::TEXT.into(),
                    width: CARD_WIDTH,
                    height: CARD_HEIGHT,
                    text: Some(String::new()),
                    ..Node::default()
                },
                self.at,
                window,
                cx,
            );
        });
    }

    fn add_link(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.surface.update(cx, |surface, cx| {
            surface.create_node(
                Node {
                    kind: model::LINK.into(),
                    width: CARD_WIDTH,
                    height: 360,
                    ..Node::default()
                },
                self.at,
                window,
                cx,
            );
        });
    }

    fn add_web(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.surface.update(cx, |surface, cx| {
            surface.create_node(
                Node {
                    kind: artifact::canvas::web::KIND.into(),
                    width: 960,
                    height: 600,
                    ..Node::default()
                },
                self.at,
                window,
                cx,
            );
        });
    }

    fn add_group(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.surface.update(cx, |surface, cx| {
            surface.create_node(
                Node {
                    kind: model::GROUP.into(),
                    width: GROUP_WIDTH,
                    height: GROUP_HEIGHT,
                    label: Some("Group".into()),
                    ..Node::default()
                },
                (self.at.0 - GROUP_WIDTH / 2, self.at.1 - GROUP_HEIGHT / 2),
                window,
                cx,
            );
        });
    }

    fn group_selection(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.surface.update(cx, |surface, cx| {
            let added =
                surface.update_editor(cx, |editor| editor.group_selected("Group", GROUP_PADDING));
            surface.edit_added(added, window, cx);
        });
    }

    fn navigate(
        &mut self,
        command: fn(&mut CanvasEditor),
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.surface
            .update(cx, |surface, cx| surface.update_editor(cx, command));
        window.focus(&self.surface.focus_handle(cx), cx);
    }

    /// Take the zoom menu's step `zoom`.
    fn zoom(&mut self, zoom: Zoom, window: &mut Window, cx: &mut Context<Self>) {
        self.surface.update(cx, |surface, cx| {
            surface.update_editor(cx, |editor| match zoom {
                Zoom::In => editor.zoom_in(),
                Zoom::Out => editor.zoom_out(),
                Zoom::Fit => editor.fit(),
                Zoom::To(scale) => editor.set_zoom(scale),
            })
        });
        window.focus(&self.surface.focus_handle(cx), cx);
    }
}

impl canvas_kit::Pans for CanvasView {
    fn pan_from(&mut self) -> &mut Option<gpui::Point<gpui::Pixels>> {
        &mut self.pan_from
    }

    fn pan(&mut self, delta: gpui::Point<gpui::Pixels>, cx: &mut Context<Self>) {
        self.surface.update(cx, |surface, cx| {
            surface.update_editor(cx, |editor| {
                editor.pan_by(delta.x.as_f32(), delta.y.as_f32())
            })
        });
    }
}

impl InWindow for CanvasView {
    fn root(&self) -> &WeakEntity<Cydonia> {
        &self.root
    }
}

impl MenuHost for CanvasView {
    type Key = Menu;
    fn menu(&self) -> &ContextMenu<Self, Menu> {
        &self.menu
    }
    fn menu_mut(&mut self) -> &mut ContextMenu<Self, Menu> {
        &mut self.menu
    }
}
impl Focusable for CanvasView {
    fn focus_handle(&self, cx: &App) -> FocusHandle {
        self.surface.read(cx).focus_handle(cx)
    }
}
impl Runs for CanvasView {
    fn shown(&mut self) -> &mut Shown {
        &mut self.shown
    }

    fn running(&self) -> usize {
        self.pages.len()
    }

    fn may_rest(&self) -> bool {
        !self.shown.is_some()
    }

    fn rest(&mut self) {
        self.pages.clear();
    }
}

impl Render for CanvasView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        Shown::track(self, window, cx);
        if self._events.is_none() {
            self._events = Some(cx.subscribe_in(
                &self.surface,
                window,
                |this, _, event: &CanvasEvent, window, cx| {
                    if let CanvasEvent::OpenRequested { id } = event {
                        let node = this.surface.read(cx).editor().canvas().node(id).cloned();
                        match node {
                            Some(node) if node.kind == artifact::canvas::web::KIND => {
                                this.pages.interact(&node, true, window, cx)
                            }
                            Some(node) => this.open_source(&node, window, cx),
                            None => {}
                        }
                    }
                    if let CanvasEvent::EditRequested { id } = event {
                        let node = this.surface.read(cx).editor().canvas().node(id);
                        if node.is_some_and(|node| {
                            node.kind == model::FILE
                                || (node.kind == artifact::canvas::web::KIND && node.file.is_some())
                        }) {
                            this.pick_files(Some(id.clone()), cx);
                        } else {
                            this.pick_reference(Some(id.clone()), window, cx);
                        }
                    }
                    if let CanvasEvent::FilesDropped { at, paths } = event {
                        this.at = (at.x.round() as i64, at.y.round() as i64);
                        this.add_files(paths.clone(), None, cx);
                    }
                    if let CanvasEvent::ContextMenu { position, at, item } = event {
                        this.at = (at.x.round() as i64, at.y.round() as i64);
                        this.toggle_menu(
                            Menu::Context,
                            Place::At(*position),
                            |this, _, cx| {
                                this.rows(
                                    if item.is_none() {
                                        Scope::Background
                                    } else {
                                        Scope::Selection
                                    },
                                    cx,
                                )
                            },
                            window,
                            cx,
                        );
                    }
                },
            ));
        }
        let theme = Theme::of(cx).clone();
        let error = self.error.clone();
        div()
            .flex_1()
            .min_w_0()
            .size_full()
            .min_h_0()
            .relative()
            .on_action(cx.listener(|this, _: &SelectTool, window, cx| {
                this.use_tool(CanvasTool::Select, window, cx)
            }))
            .on_action(cx.listener(|this, _: &HandTool, window, cx| {
                this.use_tool(CanvasTool::Hand, window, cx)
            }))
            .on_action(cx.listener(|this, _: &NoteTool, window, cx| {
                this.use_tool(CanvasTool::Note, window, cx)
            }))
            .on_action(cx.listener(|this, _: &ShapeTool, window, cx| {
                this.use_tool(CanvasTool::Shape, window, cx)
            }))
            .on_action(cx.listener(|this, _: &ArrowTool, window, cx| {
                this.use_tool(CanvasTool::Arrow, window, cx)
            }))
            .on_action(cx.listener(|this, _: &TextTool, window, cx| {
                this.use_tool(CanvasTool::Text, window, cx)
            }))
            .on_action(cx.listener(|this, _: &FrameTool, window, cx| {
                this.use_tool(CanvasTool::Frame, window, cx)
            }))
            .child(self.surface.clone())
            .when(self.hand, |view| {
                view.child(canvas_kit::hand("canvas-hand", self.pan_from.is_some(), cx))
            })
            .children(self.reference_picker(cx))
            .child(
                div()
                    .absolute()
                    .bottom(px(12.))
                    .left(px(12.))
                    .right(px(12.))
                    .child(
                        self.chrome.clone().cached(
                            StyleRefinement::default()
                                .w_full()
                                .h(px(canvas_kit::TOOL_ROW_HEIGHT)),
                        ),
                    ),
            )
            .child(
                div()
                    .absolute()
                    .top(px(GUTTER))
                    .right(px(GUTTER))
                    .child(self.zoom_corner.clone()),
            )
            .when(self.exporting_image, |element| {
                element.child(
                    theme
                        .group_box()
                        .absolute()
                        .bottom(px(60.))
                        .left(px(12.))
                        .p(px(8.))
                        .child(
                            div()
                                .text_style(TextStyle::Callout)
                                .child("Exporting image…"),
                        ),
                )
            })
            .when_some(error, |element, message| {
                element.child(
                    theme
                        .group_box()
                        .absolute()
                        .top(px(12.))
                        .left(px(12.))
                        .right(px(12.))
                        .p(px(12.))
                        .gap(px(8.))
                        .child(
                            div()
                                .text_style(TextStyle::Callout)
                                .text_color(theme.danger)
                                .child(message),
                        )
                        .child(
                            Button::new("canvas-reload", "Reload saved canvas").on_press(
                                cx.listener(|this, _, window, cx| {
                                    this.source.update(cx, |source, cx| source.reload(cx));
                                    window.focus(&this.focus_handle(cx), cx);
                                }),
                            ),
                        )
                        .child(Button::new("canvas-keep", "Save my version").on_press(
                            cx.listener(|this, _, window, cx| {
                                this.source.update(cx, |source, cx| source.keep(cx));
                                window.focus(&this.focus_handle(cx), cx);
                            }),
                        )),
                )
            })
            .children(self.menu_here(&Menu::Context, "canvas-context-menu", window, cx))
    }
}

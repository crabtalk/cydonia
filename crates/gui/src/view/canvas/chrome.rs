use crate::view::{
    canvas::{
        CanvasView, GROUP_HEIGHT, GROUP_WIDTH, Menu,
        actions::{SHAPES, Scope},
    },
    kit::{
        canvas::{self as canvas_kit, TOOL_PADDING},
        menu::{self, MenuHost as _},
    },
};
use bezel::{
    gpui::{
        AnyElement, App, Context, Entity, Focusable as _, Render, WeakEntity, Window, div,
        prelude::*,
    },
    theme::{Glass, SurfaceStyle, Theme},
    ui::{
        context_menu::Place,
        icons,
        menu::Item,
        surface,
        tooltip::{Tooltip, TooltipExt as _},
        widgets::Controls as _,
    },
};
use canvas::{
    CanvasView as Surface,
    model::{self, Node, Shape, TextMode},
    tool::{Armed, Placement},
};

pub(super) const HEIGHT: f32 = Theme::BUTTON_HEIGHT + 2. * (TOOL_PADDING + 1.);
/// A note's side, and its colour: the yellow preset.
const NOTE_SIZE: i64 = 240;
pub(crate) const NOTE_COLOR: &str = "3";
const SHAPE_WIDTH: i64 = 240;
const SHAPE_HEIGHT: i64 = 160;
const LABEL_WIDTH: i64 = 240;
const LABEL_HEIGHT: i64 = 40;
/// The dock's tools in order: the tool, its button's id, its name and key,
/// and its mark.
pub(crate) const TOOLS: [(CanvasTool, &str, &str, &str, &[u8]); 7] = [
    (
        CanvasTool::Select,
        "canvas-tool-select",
        "Select",
        "v",
        icons::glyph::MousePointer2,
    ),
    (
        CanvasTool::Hand,
        "canvas-tool-hand",
        "Hand",
        "h",
        icons::glyph::Hand,
    ),
    (
        CanvasTool::Note,
        "canvas-tool-note",
        "Note",
        "n",
        icons::glyph::StickyNote,
    ),
    (
        CanvasTool::Shape,
        "canvas-tool-shape",
        "Shape",
        "r",
        icons::glyph::Shapes,
    ),
    (
        CanvasTool::Arrow,
        "canvas-tool-arrow",
        "Arrow",
        "a",
        icons::glyph::MoveUpRight,
    ),
    (
        CanvasTool::Text,
        "canvas-tool-text",
        "Text",
        "t",
        icons::glyph::Type,
    ),
    (
        CanvasTool::Frame,
        "canvas-tool-frame",
        "Frame",
        "f",
        icons::glyph::Frame,
    ),
];

/// The tools along the bottom of the canvas, drawn again when the canvas
/// becomes read-only or editable or a tool is armed, never as the camera
/// moves.
pub(super) struct Chrome {
    owner: WeakEntity<CanvasView>,
    read_only: bool,
    armed: Option<Armed>,
}
impl Chrome {
    pub(super) fn new(
        owner: WeakEntity<CanvasView>,
        surface: &Entity<Surface>,
        cx: &mut Context<Self>,
    ) -> Self {
        if let Some(owner) = owner.upgrade() {
            cx.observe(&owner, |_, _, cx| cx.notify()).detach();
        }
        cx.observe(surface, |this, surface, cx| {
            let editor = surface.read(cx).editor();
            let read_only = editor.options().read_only;
            let armed = editor.armed().cloned();
            if this.read_only != read_only || this.armed != armed {
                this.read_only = read_only;
                this.armed = armed;
                cx.notify();
            }
        })
        .detach();
        let editor = surface.read(cx).editor();
        Self {
            owner,
            read_only: editor.options().read_only,
            armed: editor.armed().cloned(),
        }
    }
}
impl Render for Chrome {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.owner
            .update(cx, |owner, cx| owner.tools(window, cx))
            .unwrap_or_else(|_| div().into_any_element())
    }
}

/// The zoom in the top right corner, drawn again when the zoom changes.
pub(super) struct ZoomCorner {
    owner: WeakEntity<CanvasView>,
    zoom: f32,
}
impl ZoomCorner {
    pub(super) fn new(
        owner: WeakEntity<CanvasView>,
        surface: &Entity<Surface>,
        cx: &mut Context<Self>,
    ) -> Self {
        if let Some(owner) = owner.upgrade() {
            cx.observe(&owner, |_, _, cx| cx.notify()).detach();
        }
        cx.observe(surface, |this, surface, cx| {
            let zoom = surface.read(cx).editor().zoom();
            if this.zoom != zoom {
                this.zoom = zoom;
                cx.notify();
            }
        })
        .detach();
        Self {
            owner,
            zoom: surface.read(cx).editor().zoom(),
        }
    }
}
impl Render for ZoomCorner {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let zoom = self.zoom;
        self.owner
            .update(cx, |owner, cx| owner.zoom_corner(zoom, window, cx))
            .unwrap_or_else(|_| div().into_any_element())
    }
}

impl CanvasView {
    fn tools(&mut self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let theme = Theme::of(cx).clone();
        let read_only = self.surface.read(cx).editor().options().read_only;
        let actions = menu::button(
            "canvas-actions",
            icons::account::Settings,
            menu::Reveal::Always,
            self.menu.key() == Some(&Menu::Actions),
            cx,
        )
        .with_tooltip(|window, cx| Tooltip::text("Canvas actions", window, cx))
        .on_click(cx.listener(|this, _, window, cx| {
            this.at = this.surface.read(cx).editor().center();
            this.toggle_menu(
                Menu::Actions,
                Place::Above,
                |this, _, cx| this.rows(Scope::Actions, cx),
                window,
                cx,
            );
        }));
        let actions = self
            .menu_trigger(actions, Menu::Actions, cx)
            .children(self.menu_here(&Menu::Actions, "canvas-actions-menu", window, cx));
        let current = self.tool(cx);
        let tools = TOOLS
            .into_iter()
            .filter(|(tool, ..)| !read_only || !tool.places())
            .map(|(tool, id, label, key, icon)| {
                let button = theme
                    .toggle_group_icon(icon, tool == current)
                    .id(id)
                    .with_tooltip(move |window, cx| Tooltip::with_keystroke(label, key, window, cx))
                    .on_click(cx.listener(move |this, _, window, cx| {
                        match tool == CanvasTool::Shape && this.tool(cx) == CanvasTool::Shape {
                            true => this.toggle_shape_menu(window, cx),
                            false => this.use_tool(tool, window, cx),
                        }
                    }));
                match tool {
                    CanvasTool::Shape => self
                        .menu_trigger(button, Menu::Shape, cx)
                        .children(self.menu_here(&Menu::Shape, "canvas-shape-menu", window, cx))
                        .into_any_element(),
                    _ => button.into_any_element(),
                }
            });
        let row = canvas_kit::tool_row()
            .children(tools)
            .child(canvas_kit::tool_divider(&theme))
            .child(actions);
        div()
            .w_full()
            .flex()
            .justify_center()
            .child(div().occlude().child(surface::of(
                "canvas-tools",
                SurfaceStyle::Glass(Glass::Regular),
                move |_, _, _| row,
            )))
            .into_any_element()
    }

    /// The tool a press on the canvas is for now.
    pub(super) fn tool(&self, cx: &App) -> CanvasTool {
        if self.hand {
            return CanvasTool::Hand;
        }
        let editor = self.surface.read(cx).editor();
        let Some(armed) = editor.armed() else {
            return CanvasTool::Select;
        };
        TOOLS
            .into_iter()
            .map(|(tool, ..)| tool)
            .find(|tool| tool.placement(self.shape).as_ref() == Some(&armed.placement))
            .unwrap_or(CanvasTool::Select)
    }

    /// Make `tool` the one a press on the canvas is for.
    pub(super) fn use_tool(
        &mut self,
        tool: CanvasTool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.hand = tool == CanvasTool::Hand;
        let read_only = self.surface.read(cx).editor().options().read_only;
        let armed = tool
            .placement(self.shape)
            .filter(|_| !read_only)
            .map(|placement| Armed {
                placement,
                sticky: false,
            });
        self.surface.update(cx, |surface, cx| {
            surface.update_editor(cx, |editor| editor.arm(armed))
        });
        window.focus(&self.surface.focus_handle(cx), cx);
        cx.notify();
    }

    /// The outlines the Shape tool puts down, under its button.
    fn toggle_shape_menu(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.toggle_menu(
            Menu::Shape,
            Place::Above,
            |this, _, _| {
                SHAPES
                    .into_iter()
                    .map(|(shape, label)| {
                        menu::row(
                            Item::action(label).checked(shape == this.shape),
                            move |this: &mut Self, window, cx| {
                                this.shape = shape;
                                this.use_tool(CanvasTool::Shape, window, cx);
                            },
                        )
                    })
                    .collect()
            },
            window,
            cx,
        );
    }

    fn zoom_corner(
        &mut self,
        zoom: f32,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let view = cx.entity();
        div()
            .relative()
            .occlude()
            .child(surface::of(
                "canvas-zoom-glass",
                SurfaceStyle::Glass(Glass::Regular),
                move |theme, _, cx| {
                    view.update(cx, |this, cx| {
                        let button = canvas_kit::zoom_button("canvas-zoom", theme, zoom).on_click(
                            cx.listener(|this, _, window, cx| this.toggle_zoom_menu(window, cx)),
                        );
                        this.menu_trigger(button, Menu::Zoom, cx)
                    })
                },
            ))
            .children(self.menu_here(&Menu::Zoom, "canvas-zoom-menu", window, cx))
            .into_any_element()
    }

    fn toggle_zoom_menu(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.toggle_menu(
            Menu::Zoom,
            Place::BelowEnd,
            |_, window, cx| canvas_kit::zoom_rows(Self::zoom, window, cx),
            window,
            cx,
        );
    }
}

/// What a press on the canvas does, as the dock picks it.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum CanvasTool {
    Select,
    Hand,
    Note,
    Shape,
    Arrow,
    Text,
    Frame,
}

impl CanvasTool {
    /// Whether it puts something on the canvas.
    fn places(self) -> bool {
        !matches!(self, Self::Select | Self::Hand)
    }

    /// What it puts down, a shape tool's in the outline `shape`.
    fn placement(self, shape: Shape) -> Option<Placement> {
        let node = |node: Node| Some(Placement::Node(Box::new(node)));
        match self {
            Self::Select | Self::Hand => None,
            Self::Note => node(Node {
                kind: model::TEXT.into(),
                width: NOTE_SIZE,
                height: NOTE_SIZE,
                color: Some(NOTE_COLOR.into()),
                text: Some(String::new()),
                ..Node::default()
            }),
            Self::Shape => node(Node {
                kind: model::TEXT.into(),
                width: SHAPE_WIDTH,
                height: SHAPE_HEIGHT,
                text: Some(String::new()),
                shape: (shape != Shape::Rect).then_some(shape),
                ..Node::default()
            }),
            Self::Arrow => Some(Placement::Edge),
            Self::Text => node(Node {
                kind: model::TEXT.into(),
                width: LABEL_WIDTH,
                height: LABEL_HEIGHT,
                text: Some(String::new()),
                text_mode: Some(TextMode::Label),
                ..Node::default()
            }),
            Self::Frame => node(Node {
                kind: model::GROUP.into(),
                width: GROUP_WIDTH,
                height: GROUP_HEIGHT,
                label: Some("Frame".into()),
                ..Node::default()
            }),
        }
    }
}

#[cfg(test)]
#[path = "../../../tests/unit/canvas_chrome.rs"]
mod tests;

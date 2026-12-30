//! What the canvas, the design and the film draw over their surface alike: the
//! glass row their tools sit in, and the zoom read as a percentage with its menu.

use crate::{
    model::workspace::{Entry, Workspace},
    view::kit::menu::{self, Act},
};
use bezel::{
    gpui::{
        App, Context, CursorStyle, Div, Entity, MouseButton, MouseDownEvent, MouseMoveEvent,
        MouseUpEvent, Pixels, Point, ScrollEvent, Stateful, Window, div, prelude::*, px,
    },
    theme::Theme,
    ui::{
        menu::Item,
        tooltip::{Tooltip, TooltipExt as _},
        widgets::Controls as _,
    },
};
use canvas::{CONTEXT, CanvasView, Opening, keys};

const TOOL_PADDING: f32 = 4.;
/// How tall a [`tool_row`] is, its surface's edge included.
pub(crate) const TOOL_ROW_HEIGHT: f32 = Theme::BUTTON_HEIGHT + 2. * (TOOL_PADDING + 1.);
/// How tall the glass triggers in a view's top corner are.
pub(crate) const CORNER_HEIGHT: f32 = Theme::BUTTON_HEIGHT + 4.;
/// How far a canvas zooms out.
pub(crate) const MIN_ZOOM: f32 = 0.02;
/// What one zoom in multiplies the zoom by.
pub(crate) const ZOOM_STEP: f32 = 2.;
/// The zooms the zoom menu offers by name.
pub(crate) const ZOOM_LEVELS: [f32; 3] = [0.5, 1., 2.];

/// A step the zoom menu takes.
#[derive(Clone, Copy)]
pub(crate) enum Zoom {
    In,
    Out,
    Fit,
    /// To this scale of the content's own pixels.
    To(f32),
}

/// Open `surface` where `entry` was last looked at, or as `otherwise` where it
/// never was, and note on `workspace` where it looks as that moves.
pub(crate) fn remember<V: 'static>(
    surface: &Entity<CanvasView>,
    entry: Entry,
    workspace: Entity<Workspace>,
    otherwise: Option<Opening>,
    cx: &mut Context<V>,
) {
    let opening = workspace
        .read(cx)
        .camera(&entry)
        .map(Opening::At)
        .or(otherwise);
    if let Some(opening) = opening {
        surface.update(cx, |surface, cx| {
            surface.update_editor(cx, |editor| editor.open_with(opening))
        });
    }
    let mut noted = None;
    cx.observe(surface, move |_, surface, cx| {
        let camera = surface.read(cx).editor().camera();
        if camera.is_some() && camera != noted {
            noted = camera;
            if let Some(camera) = camera {
                workspace.update(cx, |workspace, _| workspace.set_camera(&entry, camera));
            }
        }
    })
    .detach();
}

/// A view a hand pans: it keeps where the hand's drag last was, and moves
/// what it shows by a drag's or a wheel's delta.
pub(crate) trait Pans: Sized + 'static {
    fn pan_from(&mut self) -> &mut Option<Point<Pixels>>;
    fn pan(&mut self, delta: Point<Pixels>, cx: &mut Context<Self>);
}

/// Over the view while the hand is the tool: a drag or a wheel pans, and
/// nothing under it takes the press.
pub(crate) fn hand<V: Pans>(
    id: &'static str,
    grabbing: bool,
    cx: &mut Context<V>,
) -> Stateful<Div> {
    div()
        .id(id)
        .absolute()
        .inset_0()
        .occlude()
        .map(|el| match grabbing {
            true => el.cursor(CursorStyle::ClosedHand),
            false => el.cursor(CursorStyle::OpenHand),
        })
        .on_mouse_down(
            MouseButton::Left,
            cx.listener(|this, event: &MouseDownEvent, _, cx| {
                *this.pan_from() = Some(event.position);
                cx.notify();
            }),
        )
        .on_mouse_move(cx.listener(|this, event: &MouseMoveEvent, _, cx| {
            let Some(from) = *this.pan_from() else { return };
            if event.pressed_button != Some(MouseButton::Left) {
                *this.pan_from() = None;
                cx.notify();
                return;
            }
            *this.pan_from() = Some(event.position);
            this.pan(event.position - from, cx);
        }))
        .on_mouse_up(
            MouseButton::Left,
            cx.listener(|this, _: &MouseUpEvent, _, cx| {
                *this.pan_from() = None;
                cx.notify();
            }),
        )
        .on_scroll(cx.listener(|this, event: &ScrollEvent, window, cx| {
            this.pan(event.delta.pixel_delta(window.line_height()), cx);
        }))
}

/// The padded row a glass tool group lays its buttons in.
pub(crate) fn tool_row() -> Div {
    div()
        .rounded(px(Theme::surface_radius()))
        .flex()
        .flex_row()
        .items_center()
        .p(px(TOOL_PADDING + 1.))
        .gap(px(2.))
}

/// The rule between a tool row's groups.
pub(crate) fn tool_divider(theme: &Theme) -> Div {
    div().w(px(1.)).h(px(16.)).mx(px(4.)).bg(theme.border)
}

/// A scale as the zoom reads it.
pub(crate) fn percent(scale: f32) -> String {
    format!("{}%", (scale * 100.).round())
}

/// The zoom at `scale`, read as a percentage: the trigger of the zoom menu,
/// for a glass surface.
pub(crate) fn zoom_button(id: &'static str, theme: &Theme, scale: f32) -> Stateful<Div> {
    theme
        .select_trigger_with(None::<Div>, percent(scale))
        .id(id)
        .rounded(px(Theme::surface_radius()))
        .border_0()
        .py(px(0.))
        .h(px(CORNER_HEIGHT))
        .w(px(76.))
        .with_tooltip(|window, cx| Tooltip::text("Zoom", window, cx))
}

/// The zoom menu's rows, each taking its step through `zoom` and showing the
/// canvas's shortcut for it.
pub(crate) fn zoom_rows<V: 'static>(
    zoom: fn(&mut V, Zoom, &mut Window, &mut Context<V>),
    window: &Window,
    cx: &App,
) -> Vec<(Item, Act<V>)> {
    let step = |to| {
        move |this: &mut V, window: &mut Window, cx: &mut Context<V>| zoom(this, to, window, cx)
    };
    let mut rows = vec![
        menu::row(
            Item::action("Zoom in").with_shortcut_in(&keys::ZoomIn, CONTEXT, window, cx),
            step(Zoom::In),
        ),
        menu::row(
            Item::action("Zoom out").with_shortcut_in(&keys::ZoomOut, CONTEXT, window, cx),
            step(Zoom::Out),
        ),
        menu::row(
            Item::action("Zoom to fit").with_shortcut_in(&keys::Fit, CONTEXT, window, cx),
            step(Zoom::Fit),
        ),
        menu::row(Item::Separator, |_: &mut V, _, _| {}),
    ];
    rows.extend(ZOOM_LEVELS.map(|level| {
        let item = Item::action(format!("Zoom to {}", percent(level)));
        let item = match level == 1. {
            true => item.with_shortcut_in(&keys::ResetZoom, CONTEXT, window, cx),
            false => item,
        };
        menu::row(item, step(Zoom::To(level)))
    }));
    rows
}

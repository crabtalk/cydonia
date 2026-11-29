use crate::view::{
    design::{DesignMenu, DesignView, GUTTER, Tool},
    kit::{
        canvas,
        menu::MenuHost as _,
        web::{self, ViewportLook as _},
    },
};
use artifact::{design::Design, web::Viewport};
use bezel::{
    gpui::{Context, Div, Entity, Render, WeakEntity, Window, div, prelude::*, px},
    theme::{Glass, SurfaceStyle, Theme},
    ui::{
        context_menu::{ContextMenu, Place},
        icons, surface,
        tooltip::Tooltip,
        widgets::{ButtonStyle, Buttons as _, Controls as _},
    },
};

pub(super) struct ViewportButton {
    owner: WeakEntity<DesignView>,
    source: Entity<Design>,
    menu: ContextMenu<Self>,
}

impl ViewportButton {
    pub(super) fn new(
        owner: WeakEntity<DesignView>,
        source: Entity<Design>,
        cx: &mut Context<Self>,
    ) -> Self {
        cx.observe(&source, |_, _, cx| cx.notify()).detach();
        Self {
            owner,
            source,
            menu: ContextMenu::default(),
        }
    }

    fn toggle(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        ContextMenu::toggle(
            self,
            |this| &mut this.menu,
            (),
            Place::BelowEnd,
            |this, _, cx| {
                (
                    web::viewport_items(Some(this.source.read(cx).viewport)),
                    Self::choose,
                )
            },
            window,
            cx,
        );
    }

    fn choose(&mut self, path: &[usize], window: &mut Window, cx: &mut Context<Self>) {
        let Some(preset) = path
            .first()
            .and_then(|index| Viewport::PRESETS.get(*index))
            .copied()
        else {
            return;
        };
        let _ = self.owner.update(cx, |view, cx| {
            view.defer_edit(
                window,
                cx,
                move |workspace, entry, cx| {
                    workspace.edit_design(
                        entry,
                        |design| {
                            design.viewport = preset;
                            Ok(())
                        },
                        cx,
                    )
                },
                |_, (), _| {},
            );
        });
    }
}

impl Render for ViewportButton {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let viewport = self.source.read(cx).viewport;
        let picker = cx.entity();
        let button = surface::of(
            "design-viewport-glass",
            SurfaceStyle::Glass(Glass::Regular),
            move |theme, _, cx| {
                picker.update(cx, |_, cx| {
                    let icon = icons::icon(viewport.icon())
                        .size(px(14.))
                        .text_color(theme.text_muted);
                    let button = theme
                        .select_trigger_with(Some(icon), viewport.title())
                        .id("design-viewport")
                        .rounded(px(Theme::surface_radius()))
                        .border_0()
                        .py(px(0.))
                        .h(px(Theme::BUTTON_HEIGHT + 4.))
                        .w(px(124.))
                        .tooltip(|window, cx| Tooltip::text("Artboard viewport", window, cx))
                        .on_click(cx.listener(|this, _, window, cx| this.toggle(window, cx)));
                    ContextMenu::trigger(button, |this| &mut this.menu, (), cx)
                })
            },
        );
        div()
            .relative()
            .flex_none()
            .child(button)
            .children(
                self.menu
                    .render("design-viewport-menu", |this| &mut this.menu, window, cx),
            )
    }
}

impl DesignView {
    /// The top left: all the artboards on the canvas, or one open.
    pub(super) fn view_switch(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let view = cx.entity();
        div()
            .absolute()
            .top(px(GUTTER))
            .left(px(GUTTER))
            .child(surface::of(
                "design-view-switch",
                SurfaceStyle::Glass(Glass::Regular),
                move |theme, _, cx| view.update(cx, |this, cx| this.view_switch_row(theme, cx)),
            ))
    }

    fn view_switch_row(&self, theme: &Theme, cx: &mut Context<Self>) -> Div {
        let artboards = &self.source.read(cx).artboards;
        let single = artboards
            .iter()
            .find(|artboard| Some(&artboard.id) == self.last_open.as_ref())
            .or_else(|| artboards.first())
            .map(|artboard| artboard.id.clone());
        let open = self.open.is_some();
        let all = theme
            .toggle_group_icon(icons::glyph::LayoutGrid, !open)
            .id("design-view-all")
            .tooltip(|window, cx| Tooltip::with_keystroke("All artboards", "shift-1", window, cx))
            .on_click(cx.listener(|this, _, window, cx| this.close_artboard(window, cx)));
        let one = theme
            .toggle_group_icon(icons::glyph::Square, open)
            .id("design-view-one")
            .tooltip(|window, cx| Tooltip::text("One artboard", window, cx))
            .when_some(single.filter(|_| !open), |button, id| {
                button.on_click(
                    cx.listener(move |this, _, window, cx| this.expand(id.clone(), window, cx)),
                )
            });
        canvas::tool_row().child(all).child(one)
    }

    /// The tools, floating at the bottom middle.
    pub(super) fn dock(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let view = cx.entity();
        div()
            .absolute()
            .left_0()
            .right_0()
            .bottom(px(12.))
            .flex()
            .justify_center()
            .child(surface::of(
                "design-tools",
                SurfaceStyle::Glass(Glass::Regular),
                move |theme, _, cx| view.update(cx, |this, cx| this.tools(theme, cx)),
            ))
    }

    fn tools(&self, theme: &Theme, cx: &mut Context<Self>) -> Div {
        let active = self.active_tool();
        let tools = [
            (
                Tool::Select,
                "design-tool-select",
                "Select",
                "v",
                icons::glyph::MousePointer2,
            ),
            (
                Tool::Hand,
                "design-tool-hand",
                "Hand",
                "h",
                icons::glyph::Hand,
            ),
        ]
        .map(|(tool, id, label, key, icon)| {
            theme
                .toggle_group_icon(icon, tool == active)
                .id(id)
                .tooltip(move |window, cx| Tooltip::with_keystroke(label, key, window, cx))
                .on_click(cx.listener(move |this, _, _, cx| this.set_tool(tool, cx)))
        });
        let add = theme
            .icon_button(icons::math::Plus, ButtonStyle::Ghost, None)
            .id("design-new-artboard")
            .tooltip(|window, cx| Tooltip::text("New artboard", window, cx))
            .on_click(cx.listener(|this, _, window, cx| this.new_artboard(window, cx)));
        canvas::tool_row()
            .children(tools)
            .child(canvas::tool_divider(theme))
            .child(add)
    }

    /// The top right: the viewport, then the zoom, read as a percentage, that
    /// opens the zoom menu.
    pub(super) fn corner(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let view = cx.entity();
        div()
            .absolute()
            .top(px(GUTTER))
            .right(px(GUTTER))
            .flex()
            .items_start()
            .gap(px(8.))
            .child(self.viewport_button.clone())
            .child(
                div()
                    .relative()
                    .child(surface::of(
                        "design-zoom-glass",
                        SurfaceStyle::Glass(Glass::Regular),
                        move |theme, _, cx| {
                            view.update(cx, |this, cx| {
                                let zoom =
                                    canvas::zoom_button("design-zoom", theme, this.scale(cx))
                                        .on_click(cx.listener(|this, _, window, cx| {
                                            this.toggle_zoom_menu(window, cx)
                                        }));
                                this.menu_trigger(zoom, DesignMenu::Zoom, cx)
                            })
                        },
                    ))
                    .children(self.menu_here(&DesignMenu::Zoom, "design-zoom-menu", window, cx)),
            )
    }

    fn toggle_zoom_menu(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.toggle_menu(
            DesignMenu::Zoom,
            Place::BelowEnd,
            |_, window, cx| canvas::zoom_rows(Self::zoom, window, cx),
            window,
            cx,
        );
    }
}

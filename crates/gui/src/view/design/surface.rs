use crate::view::{
    design::{
        DesignView,
        preview::{self, Revision},
    },
    kit::{rename::Renaming, web},
};
use artifact::{
    canvas::web::Source,
    design::{Cell, Design},
    kind::Kind,
};
use bezel::{
    gpui::{
        AnyElement, AppContext as _, Context, Entity, ObjectFit, SharedString, StyledImage as _,
        Window, div, img, prelude::*, px,
    },
    theme::{TextStyle, Theme, Typeset as _},
    ui::{
        icons,
        tooltip::Tooltip,
        widgets::{ButtonStyle, Buttons as _},
    },
};
use canvas::{
    CanvasEvent, CanvasView as Surface, Change, Document, Item,
    kind::{self, Capabilities, Card, Kinds},
    layout,
    model::{Canvas, Node},
};

const ARTBOARD: &str = "artboard";
const FRAME_GUTTER: i64 = 120;
/// How far the artboards zoom out.
const MIN_ZOOM: f32 = 0.02;
/// What one zoom in multiplies the zoom by.
const ZOOM_STEP: f32 = 2.;

/// Where the canvas last drew its cells: how far apart columns are, and each
/// row shown, top down, by the row it is and where its top is.
#[derive(Default)]
pub(super) struct Grid {
    pitch: i64,
    rows: Vec<(u32, i64)>,
    bottom: i64,
}

impl Grid {
    /// The cell an artboard dropped with its corner at `(x, y)` lands in: the
    /// nearest column, and the row whose top is nearest, or a new row under
    /// the last.
    fn cell(&self, (x, y): (i64, i64)) -> Cell {
        let column = (x as f64 / self.pitch.max(1) as f64).round().max(0.) as u32;
        let below = self.rows.last().map_or(0, |&(row, _)| row + 1);
        let row = self
            .rows
            .iter()
            .copied()
            .chain([(below, self.bottom)])
            .min_by_key(|&(_, top)| (top - y).abs())
            .map_or(0, |(row, _)| row);
        Cell { row, column }
    }
}

impl DesignView {
    pub(super) fn make_surface(cx: &mut Context<Self>) -> (Entity<Document>, Entity<Surface>) {
        let document = cx.new(|_| Document::new(Canvas::default()));
        let owner = cx.weak_entity();
        let kinds = Kinds::new().with(
            ARTBOARD,
            kind::Kind::new(move |node, look, _, cx| {
                owner
                    .upgrade()
                    .map(|view| view.read(cx).frame(node, &look.card, &view, cx))
                    .unwrap_or_else(|| div().into_any_element())
            })
            .can(Capabilities {
                draggable: true,
                ..Capabilities::READ_ONLY
            }),
        );
        let surface = cx.new(|cx| {
            Surface::for_document(document.clone(), layout::FREE, cx)
                .with_kinds(kinds)
                .with_options(canvas::Options {
                    min_zoom: MIN_ZOOM,
                    zoom_step: ZOOM_STEP,
                    ..Default::default()
                })
                .with_changes(|_, change| match change {
                    Change::MoveNodes { .. } => Some(change),
                    _ => None,
                })
        });
        (document, surface)
    }

    /// Moves each artboard dropped on the canvas to the cell it landed in, and
    /// opens the menu of what was right-pressed: an artboard's, or the
    /// design's over the background.
    pub(super) fn watch_surface(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.surface_events.is_some() {
            return;
        }
        self.surface_events = Some(cx.subscribe_in(
            &self.surface,
            window,
            |this, _, event: &CanvasEvent, window, cx| {
                let changes = match event {
                    CanvasEvent::Changed(changes) => changes,
                    CanvasEvent::ContextMenu { position, item, .. } => {
                        match item {
                            Some(Item::Node(id)) => {
                                this.artboard_menu(id.clone(), *position, window, cx)
                            }
                            Some(Item::Edge(_)) => {}
                            None => this.design_menu(*position, window, cx),
                        }
                        return;
                    }
                    _ => return,
                };
                let dropped: Vec<(String, Cell)> = changes
                    .iter()
                    .filter_map(|change| match change {
                        Change::MoveNodes { moves } => Some(moves),
                        _ => None,
                    })
                    .flatten()
                    .map(|(id, at)| (id.clone(), this.grid.cell(*at)))
                    .collect();
                if dropped.is_empty() {
                    return;
                }
                this.defer_edit(
                    window,
                    cx,
                    move |workspace, entry, cx| {
                        workspace.edit_design(
                            entry,
                            |design| {
                                for (id, cell) in &dropped {
                                    design.place(id, *cell);
                                }
                                Ok(())
                            },
                            cx,
                        )
                    },
                    |_, (), _| {},
                );
            },
        ));
    }

    pub(super) fn canvas(&mut self, record: &Design, cx: &mut Context<Self>) -> AnyElement {
        let width = i64::from(record.viewport.width);
        let heights: Vec<i64> = record
            .artboards
            .iter()
            .map(|artboard| {
                i64::from(
                    Revision::new(artboard, record.viewport)
                        .and_then(|key| self.thumbnails.get(&key)?.as_ref().ok())
                        .map_or(record.viewport.height, |preview| preview.height),
                )
            })
            .collect();
        let cells = record.cells();
        let mut rows: Vec<u32> = cells.iter().map(|cell| cell.row).collect();
        rows.sort_unstable();
        rows.dedup();
        let mut tops = Vec::with_capacity(rows.len());
        let mut top = 0;
        for &row in &rows {
            tops.push((row, top));
            let tallest = cells
                .iter()
                .zip(&heights)
                .filter(|(cell, _)| cell.row == row)
                .map(|(_, &height)| height)
                .max()
                .unwrap_or(0);
            top += tallest + FRAME_GUTTER;
        }
        let pitch = width + FRAME_GUTTER;
        let nodes = record
            .artboards
            .iter()
            .zip(&cells)
            .zip(&heights)
            .map(|((artboard, cell), &height)| Node {
                id: artboard.id.clone(),
                kind: ARTBOARD.into(),
                label: Some(artboard.title.clone()),
                x: i64::from(cell.column) * pitch,
                y: tops
                    .iter()
                    .find(|&&(row, _)| row == cell.row)
                    .map_or(0, |&(_, top)| top),
                width,
                height,
                ..Default::default()
            })
            .collect();
        self.grid = Grid {
            pitch,
            rows: tops,
            bottom: top,
        };
        self.document.update(cx, |document, cx| {
            document.reload(
                Canvas {
                    nodes,
                    ..Default::default()
                },
                cx,
            )
        });
        div()
            .size_full()
            .relative()
            .child(self.surface.clone())
            .when(record.artboards.is_empty(), |view| {
                view.child(
                    div()
                        .absolute()
                        .inset_0()
                        .flex()
                        .items_center()
                        .justify_center()
                        .text_style(TextStyle::Callout)
                        .text_color(Theme::of(cx).text_muted)
                        .child("Ask an agent to add an artboard."),
                )
            })
            .into_any_element()
    }

    fn frame(
        &self,
        node: &Node,
        card: &Card,
        owner: &Entity<Self>,
        cx: &bezel::gpui::App,
    ) -> AnyElement {
        let record = self.source.read(cx);
        let Some(artboard) = record
            .artboards
            .iter()
            .find(|artboard| artboard.id == node.id)
        else {
            return div().into_any_element();
        };
        let theme = Theme::of(cx);
        let key = Revision::new(artboard, record.viewport);
        let image = key.as_ref().and_then(|key| self.thumbnails.get(key));
        let detail = key
            .as_ref()
            .and_then(|key| self.details.get(key)?.preview.as_ref());
        let live = self
            .hover
            .as_ref()
            .filter(|(revision, _, _)| Some(revision) == key.as_ref());
        let id = node.id.clone();
        let hover_id = id.clone();
        let weak = owner.downgrade();
        let expand = weak.clone();
        let external = owner.downgrade();
        let path = artboard.path();
        let body = div()
            .id(SharedString::from(id.clone()))
            .size_full()
            .relative()
            .overflow_hidden()
            .border_1()
            .border_color(theme.border)
            .bg(theme.surface_card)
            .on_hover(move |over, window, cx| {
                let _ = weak.update(cx, |view, cx| {
                    view.hover_artboard(&hover_id, *over, window, cx)
                });
            })
            .child(match image {
                Some(Ok(preview)) => img(detail.unwrap_or(preview).image.clone())
                    .size_full()
                    .object_fit(ObjectFit::Fill)
                    .into_any_element(),
                state => div()
                    .size_full()
                    .flex()
                    .items_center()
                    .justify_center()
                    .text_style(TextStyle::Callout)
                    .text_color(theme.text_muted)
                    .child(
                        match (state, key.as_ref()) {
                            (Some(Err(error)), _) => error.as_str(),
                            (_, Some(_)) => "Rendering preview…",
                            _ => "Waiting for index.html",
                        }
                        .to_owned(),
                    )
                    .into_any_element(),
            })
            .children(live.map(|(_, live, _)| {
                div()
                    .absolute()
                    .inset_0()
                    .when(!live.is_ready(cx), |host| host.opacity(0.01))
                    .child(live.browser.clone())
            }));
        let extra = px((FRAME_GUTTER as f32 * card.zoom - 6.).max(0.));
        let header_width = card.size.width + extra.min((px(210.) - card.size.width).max(px(0.)));
        let renaming = Renaming::Artboard(self.entry.clone(), node.id.clone());
        let title = if self.rename.what.as_ref() == Some(&renaming) {
            self.rename.field.clone().into_any_element()
        } else {
            let rename = owner.downgrade();
            let rename_id = id.clone();
            div()
                .id("artboard-title")
                .truncate()
                .child(artboard.title.clone())
                .on_click(move |event, window, cx| {
                    if event.click_count() == 2 {
                        let _ = rename.update(cx, |view, cx| {
                            view.rename_artboard(rename_id.clone(), window, cx)
                        });
                    }
                })
                .into_any_element()
        };
        div()
            .size_full()
            .relative()
            .child(body)
            .child(
                web::frame_header(title, cx)
                    .w(header_width)
                    .child(
                        theme
                            .icon_button(icons::arrows::Maximize2, ButtonStyle::Ghost, None)
                            .id("artboard-expand")
                            .w(px(22.))
                            .flex_none()
                            .tooltip(|window, cx| Tooltip::text("Expand artboard", window, cx))
                            .on_click(move |_, window, cx| {
                                let _ = expand
                                    .update(cx, |view, cx| view.expand(id.clone(), window, cx));
                            }),
                    )
                    .child(
                        theme
                            .icon_button(icons::arrows::ExternalLink, ButtonStyle::Ghost, None)
                            .id("artboard-browser")
                            .w(px(22.))
                            .flex_none()
                            .tooltip(|window, cx| Tooltip::text("Open in browser", window, cx))
                            .on_click(move |_, _, cx| {
                                if let Some(url) = external.upgrade().and_then(|view| {
                                    let view = view.read(cx);
                                    let folder = view.store.place(Kind::Design, &view.entry.id)?;
                                    Some(
                                        Source::try_from(path.clone())
                                            .ok()?
                                            .resolve(&folder)
                                            .ok()?
                                            .url,
                                    )
                                }) {
                                    cx.open_url(&url);
                                }
                            }),
                    ),
            )
            .into_any_element()
    }

    fn hover_artboard(
        &mut self,
        id: &str,
        over: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !over {
            if self
                .hover
                .as_ref()
                .is_some_and(|(key, _, _)| key.artboard == id)
            {
                self.hover = None;
                cx.notify();
            }
            return;
        }
        if self.open.is_some() {
            return;
        }
        let record = self.source.read(cx);
        let Some(artboard) = record
            .artboards
            .iter()
            .find(|artboard| artboard.id == id)
            .cloned()
        else {
            return;
        };
        let viewport = record.viewport;
        let Some(key) = Revision::new(&artboard, viewport) else {
            return;
        };
        let Some(Ok(preview)) = self.thumbnails.get(&key) else {
            return;
        };
        let full = artifact::web::Viewport {
            height: preview.height,
            ..viewport
        };
        if let Some(folder) = self.store.place(Kind::Design, &self.entry.id)
            && let Ok(page) = preview::open(&folder, &artboard, full, false, window, cx)
        {
            let events = cx.observe(&page.browser, |_, _, cx| cx.notify());
            self.hover = Some((key, page, events));
            cx.notify();
        }
    }
}

use crate::{
    model::workspace::Showing,
    view::{
        design::{DesignView, preview},
        kit::canvas as canvas_kit,
    },
};
use artifact::{
    design::{Artboard, Cell, Design},
    reference::Within,
};
use bezel::{
    gpui::{
        AnyElement, AppContext as _, Context, Entity, ObjectFit, Pixels, SharedString,
        StyledImage as _, Window, div, img, prelude::*,
    },
    theme::{TextStyle, Theme, Typeset as _},
};
use canvas::{
    CanvasEvent, CanvasView as Surface, Change, Document, Item,
    kind::{self, Capabilities, Kinds},
    layout,
    model::{Canvas, Node},
};

const ARTBOARD: &str = "artboard";
const FRAME_GUTTER: i64 = 120;
/// How wide an artboard is drawn for its text to be at full size, in pixels.
const SAID_WIDTH: f32 = 180.;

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
                    .map(|view| view.read(cx).frame(node, look.card.size.width, &view, cx))
                    .unwrap_or_else(|| div().into_any_element())
            })
            .can(Capabilities {
                draggable: true,
                ..Capabilities::READ_ONLY
            })
            .named()
            .open_in_host(),
        );
        let surface = cx.new(|cx| {
            Surface::for_document(document.clone(), layout::FREE, cx)
                .with_kinds(kinds)
                .with_options(canvas::Options {
                    min_zoom: canvas_kit::MIN_ZOOM,
                    zoom_step: canvas_kit::ZOOM_STEP,
                    ..Default::default()
                })
                .with_changes(|_, change| match change {
                    Change::MoveNodes { .. } | Change::UpdateNode { .. } => Some(change),
                    Change::AddNode { ref node, .. }
                        if node.kind == ARTBOARD && node.url.is_some() =>
                    {
                        Some(change)
                    }
                    _ => None,
                })
        });
        (document, surface)
    }

    /// Moves each artboard dropped on the canvas to the cell it landed in,
    /// renames one given a name on the canvas, expands one double-clicked, and
    /// opens the menu of what was right-pressed: an artboard's, or the
    /// design's over the background.
    pub(super) fn watch_surface(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.surface_events.is_some() {
            return;
        }
        self.surface_events =
            Some(cx.subscribe_in(
                &self.surface,
                window,
                |this, _, event: &CanvasEvent, window, cx| {
                    let changes = match event {
                        CanvasEvent::Changed(changes) => changes,
                        CanvasEvent::OpenRequested { id } => {
                            this.expand(id.clone(), window, cx);
                            return;
                        }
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
                    let renamed: Vec<(String, String)> =
                        changes
                            .iter()
                            .filter_map(|change| match change {
                                Change::UpdateNode { node } => Some((
                                    node.id.clone(),
                                    node.label.as_deref().unwrap_or_default().trim().to_owned(),
                                )),
                                _ => None,
                            })
                            .filter(|(id, title)| {
                                !title.is_empty()
                                    && this.source.read(cx).artboards.iter().any(|artboard| {
                                        &artboard.id == id && &artboard.title != title
                                    })
                            })
                            .collect();
                    let pasted: Vec<(String, Cell)> = changes
                        .iter()
                        .filter_map(|change| match change {
                            Change::AddNode { node, .. } => {
                                Some((node.url.clone()?, this.grid.cell((node.x, node.y))))
                            }
                            _ => None,
                        })
                        .collect();
                    if dropped.is_empty() && renamed.is_empty() && pasted.is_empty() {
                        return;
                    }
                    this.defer_edit(
                        window,
                        cx,
                        move |workspace, entry, cx| {
                            if !dropped.is_empty() {
                                workspace.place_artboards(entry, dropped, cx);
                            }
                            let renames: Vec<_> = renamed
                                .iter()
                                .map(|(id, title)| workspace.rename_artboard(entry, id, title, cx))
                                .collect();
                            let copies: Vec<_> = pasted
                                .iter()
                                .map(|(link, cell)| {
                                    workspace.copy_artboard(entry, link, Some(*cell), cx)
                                })
                                .collect();
                            cx.background_spawn(async move {
                                for rename in renames {
                                    rename.await?;
                                }
                                for copy in copies {
                                    copy.await?;
                                }
                                Ok(())
                            })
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
                    self.revision(artboard, record.viewport)
                        .and_then(|key| self.kept(&key, cx))
                        .map_or(record.viewport.height, |kept| kept.height),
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
        let workspace = self
            .root
            .upgrade()
            .map(|root| root.read(cx).workspace.clone());
        let showing = Showing::Design(self.entry.id.clone());
        let link = |artboard: &Artboard| {
            let id = artboard.id.parse().ok()?;
            workspace.as_ref()?.read(cx).link_within(
                self.entry.project,
                &showing,
                Some(Within::Sheet {
                    id: Some(id),
                    range: None,
                }),
                cx,
            )
        };
        let nodes = record
            .artboards
            .iter()
            .zip(&cells)
            .zip(&heights)
            .map(|((artboard, cell), &height)| Node {
                id: artboard.id.clone(),
                kind: ARTBOARD.into(),
                label: Some(artboard.title.clone()),
                url: link(artboard),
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

    /// Artboard `node`, drawn `width` wide.
    fn frame(
        &self,
        node: &Node,
        width: Pixels,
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
        let key = self.revision(artboard, record.viewport);
        let held = key.as_ref().and_then(|key| self.pictures.get(key));
        let failed = key.as_ref().and_then(|key| self.failed.get(key));
        let read = key
            .as_ref()
            .is_some_and(|key| self.saved(key, cx).is_some());
        // The said text shrinks with an artboard too small for it.
        let said = (width.as_f32() / SAID_WIDTH).min(1.);
        let live = self
            .hover
            .as_ref()
            .filter(|(revision, _, _)| Some(revision) == key.as_ref());
        let hover_id = node.id.clone();
        let weak = owner.downgrade();
        div()
            .id(SharedString::from(node.id.clone()))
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
            .child(match held.and_then(|held| held.image.clone()) {
                Some(image) => img(image)
                    .size_full()
                    .object_fit(ObjectFit::Fill)
                    .into_any_element(),
                None => div()
                    .size_full()
                    .flex()
                    .items_center()
                    .justify_center()
                    .text_style_at(TextStyle::Callout, said)
                    .text_color(theme.text_muted)
                    .child(
                        match failed {
                            Some(error) => error.as_str(),
                            // On its way from its file.
                            None if read => "",
                            None if artboard.revision.is_some() => "Rendering preview…",
                            None => "Waiting for index.html",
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
            }))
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
        let Some(key) = self.revision(&artboard, viewport) else {
            return;
        };
        let Some(height) = self.saved(&key, cx).map(|saved| saved.height) else {
            return;
        };
        let full = artifact::web::Viewport { height, ..viewport };
        if let Some(folder) = self.folder.clone()
            && let Ok(page) = preview::open(&folder, &artboard, full, false, window, cx)
        {
            let events = cx.observe(&page.browser, |_, _, cx| cx.notify());
            self.hover = Some((key, page, events));
            cx.notify();
        }
    }
}

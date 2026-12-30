//! A film's tracks, under its bar: its shots against a ruler, with a line
//! where the film is.

use crate::{
    model::settings::PLAYHEAD,
    view::{
        film::{FilmView, Menu, Selected},
        kit::menu::{self, MenuHost as _},
        window::reach::InWindow as _,
    },
};
use artifact::film::{Film, LENGTHS, Shot, ShotChange};
use bezel::{
    gpui::{
        self, AnyElement, App, Axis, Bounds, ClickEvent, Context, CursorStyle, Div, DragMoveEvent,
        Empty, MouseButton, MouseDownEvent, Pixels, Point, Stateful, Window, div, img, prelude::*,
        px, relative,
    },
    icons::Icon,
    theme::{TextStyle, Theme, Typeset as _},
    ui::{
        context_menu::Place,
        drag, icons,
        menu::Item,
        tooltip::{Tooltip, TooltipExt as _},
        widgets::{self, SliderDrag},
    },
};

/// The column the tracks' icons stand in.
const LABELS: f32 = 40.;
const RULER_HEIGHT: f32 = 26.;
const NAME_HEIGHT: f32 = 17.;
const THUMB_HEIGHT: f32 = 35.;
/// What is left free at the ends of the tracks.
const END: f32 = 16.;
/// The least time the tracks span, in milliseconds.
const SPAN: u32 = 8_000;
/// The times a ruler may be marked at, in seconds, and the least between two
/// marks, in points.
const STEPS: [u32; 9] = [1, 2, 5, 10, 15, 30, 60, 120, 300];
const APART: f32 = 56.;
/// A length set by hand is a whole number of these, in milliseconds.
const SNAP: u32 = 100;
const RULER: &str = "film-ruler";

/// A shot's edge being dragged.
pub(super) struct Trim {
    shot: String,
    /// The length it had, and has now, in milliseconds.
    from: u32,
    length: u32,
    /// Where the drag started, across the window.
    start: Pixels,
    /// The time the tracks spanned then.
    span: u32,
}

/// The drag of a shot's edge.
struct TrimDrag;

impl Trim {
    pub(super) fn apply(&self, film: &mut Film) {
        film.change(
            &self.shot,
            &ShotChange {
                length: Some(self.length),
                ..ShotChange::default()
            },
        );
    }

    /// Follow the pointer to `x`, on tracks `width` across.
    fn to(&mut self, x: Pixels, width: Pixels) {
        let by = (x - self.start) / width.max(px(1.)) * self.span as f32;
        let length = (self.from as f32 + by).max(0.) as u32;
        self.length = ((length + SNAP / 2) / SNAP * SNAP).clamp(LENGTHS.0, LENGTHS.1);
    }
}

/// The time the tracks of `film` span: some past its end, for its last shot
/// to be made longer.
fn span(film: &Film) -> u32 {
    (film.length() + film.length() / 24).max(SPAN)
}

/// A track `height` tall: its icon, then `lane`.
pub(super) fn track(
    glyph: impl Into<Icon>,
    height: f32,
    theme: &Theme,
    lane: impl IntoElement,
) -> Div {
    div()
        .flex_none()
        .h(px(height))
        .pr(px(END))
        .flex()
        .child(
            div()
                .flex_none()
                .w(px(LABELS))
                .pl(px(END))
                .flex()
                .items_center()
                .child(
                    icons::icon(glyph)
                        .size(px(14.))
                        .text_color(theme.text_faint),
                ),
        )
        .child(div().flex_1().min_w_0().child(lane))
}

/// `7s`, `2.5s`.
pub(super) fn seconds(ms: u32) -> String {
    format!("{}s", (ms / SNAP) as f32 / 10.)
}

/// What says that a shot is being made again, or has a new take to choose.
pub(super) fn mark(shot: &Shot, theme: &Theme) -> Option<impl IntoElement + use<>> {
    let (glyph, tint, said) = match shot.next.as_ref()?.note.is_empty() {
        true => (
            icons::arrows::RefreshCw,
            theme.text_muted,
            "Being made again",
        ),
        false => (icons::layout::Columns2, theme.accent, "Has a new take"),
    };
    Some(
        div()
            .id("film-shot-mark")
            .flex_none()
            .with_tooltip(move |window, cx| Tooltip::text(said, window, cx))
            .child(icons::icon(glyph).size(px(10.)).text_color(tint)),
    )
}

impl FilmView {
    pub(super) fn tracks(
        &mut self,
        film: &Film,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let source = self.source.read(cx).clone();
        self.read_stills(&source, window, cx);
        let theme = Theme::of(cx).clone();
        let span = self
            .trim
            .as_ref()
            .map_or_else(|| span(film), |trim| trim.span);
        let share = |ms: u32| relative(ms as f32 / span as f32);
        let paint = self.workspace.read(cx).settings.appearance.playhead;
        let playhead = paint.unwrap_or(PLAYHEAD).solid(&theme);
        let (lane, view) = (self.lane.clone(), cx.entity_id());
        let measure = gpui::canvas(
            move |bounds, window, _| {
                if lane.replace(bounds).size.width != bounds.size.width {
                    window.on_next_frame(move |_, cx| cx.notify(view));
                }
            },
            |_, _, _, _| {},
        )
        .absolute()
        .inset_0();
        let clips: Vec<_> = (0..film.shots.len())
            .map(|ix| {
                let clip = self.clip(film, ix, span, cx);
                self.order
                    .handle(film.shots[ix].id.clone(), clip)
                    .into_any_element()
            })
            .collect();
        let shots = self
            .order
            .region(
                "film-shots",
                (),
                Axis::Horizontal,
                div().flex().w_full().children(clips),
            )
            .w_full()
            .feedback(drag::Feedback::Indicator)
            .on_drop(cx.listener(Self::move_shot));
        let trimmed = self.trim.as_ref().and_then(|trim| {
            let ix = film.shots.iter().position(|shot| shot.id == trim.shot)?;
            let shot = &film.shots[ix];
            let held = shot.length.saturating_sub(shot.take.length);
            let said = match held {
                0 => seconds(shot.length),
                held => format!("{}, holds the last {}", seconds(shot.length), seconds(held)),
            };
            let end = film.start(ix) + shot.length;
            Some(
                div()
                    .absolute()
                    .top(px(3.))
                    .right(relative(1. - (end as f32 / span as f32).min(1.)))
                    .px(px(7.))
                    .py(px(2.))
                    .rounded(px(6.))
                    .bg(theme.text)
                    .text_color(theme.bg)
                    .text_style(TextStyle::Caption)
                    .whitespace_nowrap()
                    .child(said),
            )
        });
        div()
            .id("film-tracks-sheet")
            .relative()
            .flex_initial()
            .min_h_0()
            .flex()
            .flex_col()
            .on_drag_move(cx.listener(|this, event: &DragMoveEvent<TrimDrag>, _, cx| {
                let width = this.lane.get().size.width;
                if let Some(trim) = &mut this.trim {
                    trim.to(event.event.position.x, width);
                    cx.notify();
                }
            }))
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|this, _, window, cx| this.trimmed(window, cx)),
            )
            .on_mouse_up_out(
                MouseButton::Left,
                cx.listener(|this, _, window, cx| this.trimmed(window, cx)),
            )
            .child(
                div()
                    .flex_none()
                    .pl(px(LABELS))
                    .pr(px(END))
                    .child(self.ruler(span, cx)),
            )
            .child(track(
                icons::multimedia::Film,
                NAME_HEIGHT + THUMB_HEIGHT,
                &theme,
                shots,
            ))
            .child(self.rows(film, span, cx))
            .child(
                div()
                    .absolute()
                    .top_0()
                    .bottom_0()
                    .left(px(LABELS))
                    .right(px(END))
                    .child(measure)
                    .children(trimmed)
                    .child(
                        div()
                            .absolute()
                            .top(px(18.))
                            .bottom_0()
                            .left(share(self.at))
                            .w(px(1.))
                            .bg(playhead)
                            .child(
                                div()
                                    .absolute()
                                    .top_0()
                                    .left(px(-4.))
                                    .w(px(9.))
                                    .h(px(7.))
                                    .rounded(px(2.))
                                    .rounded_b(px(5.))
                                    .bg(playhead),
                            ),
                    ),
            )
            .into_any_element()
    }

    /// The times, which a press or a drag goes to.
    fn ruler(&self, span: u32, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = Theme::of(cx).clone();
        let width = self.lane.get().size.width.as_f32();
        let fits = |step: &&u32| (**step * 1000) as f32 / span as f32 * width >= APART;
        let step = STEPS.iter().find(fits).unwrap_or(&STEPS[STEPS.len() - 1]) * 1000;
        let marks = (0..span).step_by(step as usize).map(|at| {
            div()
                .absolute()
                .top(px(4.))
                .left(relative(at as f32 / span as f32))
                .w(px(APART))
                .when(at > 0, |mark| mark.ml(px(-APART / 2.)).text_center())
                .child(format!("{}:{:02}", at / 60_000, at / 1000 % 60))
        });
        div()
            .id(RULER)
            .relative()
            .h(px(RULER_HEIGHT))
            .overflow_hidden()
            .text_style(TextStyle::Caption)
            .text_color(theme.text_faint)
            .children(marks.collect::<Vec<_>>())
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, event: &MouseDownEvent, _, cx| {
                    let at = this.time_at(event.position, span);
                    this.seek(at, cx);
                }),
            )
            .on_drag(SliderDrag(RULER.into()), |_, _, _, cx| cx.new(|_| Empty))
            .on_drag_move(
                cx.listener(move |this, event: &DragMoveEvent<SliderDrag>, _, cx| {
                    if let Some(at) = widgets::slider_fraction(event, RULER, cx) {
                        this.seek((at * span as f32) as u32, cx);
                    }
                }),
            )
    }

    /// The time under `at`, in the window, on tracks of `span`.
    pub(super) fn time_at(&self, at: Point<Pixels>, span: u32) -> u32 {
        let lane: Bounds<Pixels> = self.lane.get();
        (widgets::axis_fraction(at, lane, Axis::Horizontal, 0.) * span as f32) as u32
    }

    fn clip(&self, film: &Film, ix: usize, span: u32, cx: &mut Context<Self>) -> Stateful<Div> {
        let theme = Theme::of(cx).clone();
        let shot = &film.shots[ix];
        let selected = self.shot_selected(&shot.id);
        let failed = self.stage.trouble(film, ix).is_some();
        let width = self.lane.get().size.width * (shot.length as f32 / span as f32);
        let thumb = THUMB_HEIGHT * film.size.width as f32 / film.size.height as f32;
        let still = self.stills.image(&shot.id).filter(|_| !failed);
        let thumbs = still.into_iter().flat_map(|still| {
            let count = (width / px(thumb)).ceil().max(1.) as usize;
            std::iter::repeat_n(still, count)
                .map(|still| img(still).flex_none().w(px(thumb)).h(px(THUMB_HEIGHT)))
        });
        let held = shot.length.saturating_sub(shot.take.length) as f32 / shot.length as f32;
        let id = shot.id.clone();
        self.with_shot_menu(div().id(("film-clip", ix)), shot, cx)
            .relative()
            .flex_none()
            .w(relative(shot.length as f32 / span as f32))
            .h(px(NAME_HEIGHT + THUMB_HEIGHT))
            .pr(px(2.))
            .child(
                div()
                    .size_full()
                    .rounded(px(6.))
                    .overflow_hidden()
                    .border_1()
                    .border_color(match (selected, failed) {
                        (true, _) => theme.accent,
                        (false, true) => theme.danger,
                        (false, false) => theme.border,
                    })
                    .bg(theme.surface_card)
                    .flex()
                    .flex_col()
                    .child(
                        div()
                            .h(px(NAME_HEIGHT))
                            .flex_none()
                            .px(px(6.))
                            .flex()
                            .items_center()
                            .gap(px(4.))
                            .text_style(TextStyle::Caption)
                            .children(mark(shot, &theme))
                            .child(div().min_w_0().truncate().child(format!(
                                "{} {}",
                                ix + 1,
                                shot.title
                            ))),
                    )
                    .child(
                        div()
                            .relative()
                            .h(px(THUMB_HEIGHT))
                            .flex()
                            .overflow_hidden()
                            .children(thumbs)
                            .when(held > 0., |thumbs| {
                                thumbs.child(
                                    div()
                                        .absolute()
                                        .top_0()
                                        .bottom_0()
                                        .right_0()
                                        .w(relative(held))
                                        .bg(gpui::pattern_slash(theme.bg.opacity(0.7), 3., 3.)),
                                )
                            }),
                    ),
            )
            .on_click(cx.listener(move |this, event: &ClickEvent, _, cx| {
                let at = this.time_at(event.position(), span);
                this.pick_clip(&id, at, cx);
            }))
            .when(selected, |clip| clip.child(self.edge(film, ix, span, cx)))
    }

    /// `drawn`, which shows `shot`, with the shot's menu while it has a next
    /// take.
    pub(super) fn with_shot_menu(
        &self,
        drawn: Stateful<Div>,
        shot: &Shot,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let Some(take) = shot.next.as_ref().map(|next| next.id.clone()) else {
            return drawn;
        };
        let shot = shot.id.clone();
        drawn.on_mouse_down(
            MouseButton::Right,
            cx.listener(move |this, event: &MouseDownEvent, window, cx| {
                this.stage.unmark(cx);
                this.selected = Some(Selected::Shot(shot.clone()));
                let (shot, take) = (shot.clone(), take.clone());
                let discard = menu::row(
                    Item::action("Discard New Version").with_icon(icons::files::Trash),
                    move |this: &mut Self, window, cx| {
                        this.settle(shot.clone(), take.clone(), false, window, cx)
                    },
                );
                let at = Place::At(event.position);
                this.toggle_menu(Menu::Clip, at, |_, _, _| vec![discard], window, cx);
            }),
        )
    }

    /// The selected shot's end, dragged to set its length.
    fn edge(&self, film: &Film, ix: usize, span: u32, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = Theme::of(cx).clone();
        let shot = &film.shots[ix];
        let (id, length) = (shot.id.clone(), shot.length);
        div()
            .id("film-clip-edge")
            .absolute()
            .top_0()
            .bottom_0()
            .right_0()
            .w(px(9.))
            .flex()
            .items_center()
            .justify_center()
            .cursor(CursorStyle::ResizeLeftRight)
            .child(
                div()
                    .w(px(3.))
                    .h(relative(0.5))
                    .rounded_full()
                    .bg(theme.accent),
            )
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, event: &MouseDownEvent, _, cx| {
                    this.pause();
                    this.trim = Some(Trim {
                        shot: id.clone(),
                        from: length,
                        length,
                        start: event.position.x,
                        span,
                    });
                    cx.stop_propagation();
                    cx.notify();
                }),
            )
            .on_drag(TrimDrag, |_, _, _, cx: &mut App| cx.new(|_| Empty))
    }

    /// Select shot `id` and go to `at`, or show its new take where there is
    /// one to choose.
    fn pick_clip(&mut self, id: &str, at: u32, cx: &mut Context<Self>) {
        let offered = |film: &Film| film.shot(id).is_some_and(|shot| shot.offered().is_some());
        if offered(self.source.read(cx)) {
            self.compare(id.to_owned(), cx);
            return;
        }
        self.stage.unmark(cx);
        self.selected = Some(Selected::Shot(id.to_owned()));
        self.seek(at, cx);
    }

    /// The edge was let go of.
    fn trimmed(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(trim) = self.trim.take() else {
            return;
        };
        cx.notify();
        if trim.length == trim.from {
            return;
        }
        // Drawn at its new length until the runtime's answer has it.
        self.source.update(cx, |film, _| trim.apply(film));
        let entry = self.entry.clone();
        self.defer_window(window, cx, move |root, _, cx| {
            root.workspace.update(cx, |workspace, cx| {
                workspace.set_shot_length(&entry, trim.shot, trim.length, cx)
            });
        });
    }

    fn move_shot(
        &mut self,
        event: &drag::Drop<(), String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let film = self.source.read(cx);
        let rest = || film.shots.iter().filter(|shot| shot.id != event.item);
        let to = match &event.before {
            Some(before) => rest().position(|shot| shot.id == *before),
            None => Some(rest().count()),
        };
        let Some(to) = to else {
            return;
        };
        let (entry, shot) = (self.entry.clone(), event.item.clone());
        self.selected = Some(Selected::Shot(shot.clone()));
        self.defer_window(window, cx, move |root, _, cx| {
            root.workspace.update(cx, |workspace, cx| {
                workspace.move_shot(&entry, shot, to, cx)
            });
        });
    }
}

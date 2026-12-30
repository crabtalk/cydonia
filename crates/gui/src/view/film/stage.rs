//! What a film's view has on screen: the film's picture, or a shot's new take
//! beside the old one, and what is selected in the picture.

use crate::view::{
    film::{FilmView, Playing, Selected, clips::Recordings, reel::Reel},
    kit::web,
    window::reach::InWindow as _,
};
use artifact::film::Film;
use bezel::{
    gpui::{
        self, AnyElement, App, Bounds, Context, FontWeight, MouseButton, MouseDownEvent,
        MouseMoveEvent, Pixels, Point, SharedString, Size, Subscription, Task, Window, div,
        prelude::*, px,
    },
    theme::{TextStyle, Theme, Typeset as _},
    ui::{
        icons,
        widgets::{ButtonStyle, Buttons as _, Content as _},
    },
};
use futures::future;
use std::{cell::Cell, rc::Rc, time::Instant};

/// Between a comparison's two pictures.
const GAP: f32 = 12.;
/// A comparison's rows over and under each picture.
const ROW: f32 = 32.;
/// The border around a picture.
const EDGE: f32 = 1.;
/// The line around what is selected in the picture, and around what is only
/// pointed at, in points.
const LINE: f32 = 2.;
const FAINT: f32 = 1.5;

/// The pages on screen, and what they were asked for.
#[derive(Default)]
pub(super) struct Stage {
    /// One for each film shown, or why they cannot be.
    pages: Option<Result<Vec<(Reel, Subscription)>, String>>,
    /// What the pages were last asked to show.
    asked: Option<Asked>,
    drawing: Option<Task<()>>,
    pointing: Option<Task<()>>,
}

#[derive(PartialEq)]
struct Asked {
    films: Vec<String>,
    at: u32,
    /// The lap it is playing.
    playing: Option<u32>,
}

impl Stage {
    fn reels(&self) -> impl Iterator<Item = &Reel> {
        let pages = self.pages.as_ref().and_then(|pages| pages.as_ref().ok());
        pages.into_iter().flatten().map(|(reel, _)| reel)
    }

    /// Open the pages again where they could not be.
    pub(super) fn retry(&mut self) {
        if matches!(self.pages, Some(Err(_))) {
            *self = Self::default();
        }
    }

    /// Why shot `ix` of `film` did not draw on the first page.
    pub(super) fn trouble(&self, film: &Film, ix: usize) -> Option<String> {
        self.reels().next()?.trouble(film, ix)
    }

    pub(super) fn unmark(&mut self, cx: &mut App) {
        self.pointing = None;
        if let Some(reel) = self.reels().next() {
            reel.unmark(cx);
        }
    }
}

impl FilmView {
    /// Show shot `id`'s new take beside the old.
    pub(super) fn compare(&mut self, id: String, cx: &mut Context<Self>) {
        let offered = self
            .source
            .read(cx)
            .shot(&id)
            .and_then(|shot| shot.offered());
        let Some(take) = offered.map(|take| take.id.clone()) else {
            return;
        };
        self.pause();
        self.seen.insert(take);
        self.board = false;
        self.selected = None;
        self.comparing = Some(id);
        self.at = 0;
        cx.notify();
    }

    /// Go back to the film, at the shot that was compared.
    pub(super) fn leave_comparison(&mut self, cx: &mut Context<Self>) {
        if self.comparing.is_some() {
            self.pause();
            self.at = self.film_time(cx);
            self.comparing = None;
        }
    }

    /// Follow the takes offered: leave the comparison of one that is no
    /// longer, and show one not shown yet, unless the film is playing or its
    /// storyboard is up.
    pub(super) fn settle_offers(&mut self, cx: &mut Context<Self>) {
        let film = self.source.read(cx);
        let offered: Vec<_> = film
            .shots
            .iter()
            .filter_map(|shot| Some((shot.id.clone(), shot.offered()?.id.clone())))
            .collect();
        self.seen
            .retain(|seen| offered.iter().any(|(_, take)| take == seen));
        let held = |id: &String| offered.iter().any(|(shot, _)| shot == id);
        if self.comparing.as_ref().is_some_and(|shot| !held(shot)) {
            self.leave_comparison(cx);
        }
        if self.comparing.is_some() || self.playing.is_some() || self.board {
            return;
        }
        let next = offered.iter().find(|(_, take)| !self.seen.contains(take));
        if let Some((shot, _)) = next {
            self.compare(shot.clone(), cx);
        }
    }

    fn choose(&mut self, new: bool, window: &mut Window, cx: &mut Context<Self>) {
        let film = self.source.read(cx);
        let take = self
            .comparing
            .as_ref()
            .and_then(|shot| Some((shot.clone(), film.shot(shot)?.next.as_ref()?.id.clone())));
        if let Some((shot, take)) = take {
            self.settle(shot, take, new, window, cx);
        }
    }

    /// Have `shot` play its next take `take` from now on, with `new`, or go
    /// without it.
    pub(super) fn settle(
        &mut self,
        shot: String,
        take: String,
        new: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let entry = self.entry.clone();
        self.defer_window(window, cx, move |root, _, cx| {
            root.workspace.update(cx, |workspace, cx| {
                workspace.choose_take(&entry, shot, take, new, cx)
            });
        });
    }

    /// Have the pages show what the view is on, `films` side by side.
    pub(super) fn draw(&mut self, films: &[Film], window: &mut Window, cx: &mut Context<Self>) {
        let pages = self.stage.pages.take().unwrap_or_else(|| Ok(Vec::new()));
        let pages = pages.and_then(|mut pages| {
            pages.truncate(films.len());
            for film in &films[pages.len()..] {
                let folder = self
                    .folder(cx)
                    .ok_or_else(|| "The film's project is closed".to_owned())?;
                let reel = Reel::open(folder, film.size, false, window, cx)?;
                // Drawn again as the page changes: it is put in the window by
                // the paint after it is built, and answers no script before
                // that.
                let redraw = cx.observe(&reel.browser, |_, _, cx| cx.notify());
                pages.push((reel, redraw));
            }
            for ((reel, _), film) in pages.iter().zip(films) {
                reel.present(film.size, window, cx)?;
            }
            Ok(pages)
        });
        self.stage.pages = Some(pages);
        self.ask(films, cx);
    }

    fn ask(&mut self, films: &[Film], cx: &mut Context<Self>) {
        let reels: Vec<_> = self.stage.reels().cloned().collect();
        if reels.len() != films.len() {
            return;
        }
        let specs: Vec<_> = reels
            .iter()
            .zip(films)
            .map(|(reel, film)| reel.spec(film))
            .collect();
        let changed = |asked: &Asked| asked.films != specs;
        if self.stage.asked.as_ref().is_some_and(changed) {
            self.drop_element();
            // Played on from where it is once the film changes under it.
            if let Some(Playing { lap, .. }) = self.playing {
                self.playing = Some(Playing {
                    from: self.position(),
                    lap,
                    began: None,
                });
            }
        }
        let playing = self.playing.as_ref();
        let asked = Asked {
            films: specs,
            at: playing.map_or(self.at, |playing| playing.from),
            playing: playing.map(|playing| playing.lap),
        };
        if self.stage.asked.as_ref() == Some(&asked) {
            return;
        }
        let unheard = films
            .first()
            .filter(|_| self.comparing.is_none())
            .filter(|film| self.recorded.as_ref().is_none_or(|held| !held.covers(film)))
            .cloned();
        let (at, playing, films) = (asked.at, asked.playing.is_some(), films.to_vec());
        self.stage.asked = Some(asked);
        self.stage.pointing = None;
        self.stage.drawing = Some(cx.spawn(async move |this, cx| {
            let on = reels.iter().zip(&films);
            let shown = on.map(|(reel, film)| {
                let mut cx = cx.clone();
                async move { reel.show(film, at, false, &mut cx).await }
            });
            let mut drawn = future::try_join_all(shown).await.map(|_| ());
            if drawn.is_ok() && playing {
                let started = reels.iter().map(|reel| {
                    let mut cx = cx.clone();
                    async move { reel.play(at, &mut cx).await }
                });
                drawn = future::try_join_all(started).await.map(|_| ());
            }
            let _ = this.update(cx, |this, cx| {
                match drawn {
                    Ok(()) => {
                        if let Some(playing) = &mut this.playing {
                            playing.began = Some(Instant::now());
                        }
                    }
                    Err(error) => {
                        this.playing = None;
                        this.stage.pages = Some(Err(error));
                    }
                }
                cx.notify();
            });
            if let (Some(film), Some(reel)) = (unheard, reels.first())
                && let Ok(files) = reel.sounds(&film, cx).await
            {
                let _ = this.update(cx, |this, cx| {
                    this.recorded = Some(Recordings::of(&film, files));
                    cx.notify();
                });
            }
        }));
    }

    /// Select what is at `share` of the picture, or with `faint` only mark it.
    fn point(&mut self, share: Point<f32>, line: f32, faint: bool, cx: &mut Context<Self>) {
        let Some(reel) = self.stage.reels().next().cloned() else {
            return;
        };
        self.stage.pointing = Some(cx.spawn(async move |this, cx| {
            let found = reel.point(share, line, faint, cx).await;
            if !faint {
                let _ = this.update(cx, |this, cx| {
                    this.selected = found.map(Selected::Element);
                    cx.notify();
                });
            }
        }));
    }

    /// The picture, with why its shot did not draw over it.
    pub(super) fn picture(&self, film: &Film, cx: &mut Context<Self>) -> AnyElement {
        let room = self.available.map(|side| side - px(2. * EDGE));
        let fit = web::fit(film.size, room);
        // Points to the film's pixels.
        let scale = film.size.width as f32 / fit.width.as_f32().max(1.);
        let bounds = Rc::new(Cell::new(Bounds::default()));
        let measured = bounds.clone();
        let share = move |at: Point<Pixels>| {
            let bounds: Bounds<Pixels> = bounds.get();
            let from = at - bounds.origin;
            gpui::point(
                from.x / bounds.size.width.max(px(1.)),
                from.y / bounds.size.height.max(px(1.)),
            )
        };
        let pointed = share.clone();
        div()
            .size_full()
            .flex()
            .items_center()
            .justify_center()
            .child(
                self.frame(film, 0, fit, cx)
                    .id("film-picture")
                    .child(
                        gpui::canvas(move |at, _, _| measured.set(at), |_, _, _, _| {})
                            .absolute()
                            .inset_0(),
                    )
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |this, event: &MouseDownEvent, _, cx| {
                            if this.playing.is_some() {
                                this.pause();
                            } else {
                                this.selected = None;
                                this.point(share(event.position), LINE * scale, false, cx);
                            }
                            cx.notify();
                        }),
                    )
                    .on_mouse_move(cx.listener(move |this, event: &MouseMoveEvent, _, cx| {
                        let picked = matches!(this.selected, Some(Selected::Element(_)));
                        if this.playing.is_none() && !picked {
                            this.point(pointed(event.position), FAINT * scale, true, cx);
                        }
                    }))
                    .on_hover(cx.listener(|this, over: &bool, _, cx| {
                        let picked = matches!(this.selected, Some(Selected::Element(_)));
                        if !over && !picked {
                            this.stage.unmark(cx);
                        }
                    })),
            )
            .into_any_element()
    }

    /// `film` on page `page`, `size` across, with why its shot did not draw
    /// over it.
    fn frame(
        &self,
        film: &Film,
        page: usize,
        size: Size<Pixels>,
        cx: &mut Context<Self>,
    ) -> gpui::Div {
        let theme = Theme::of(cx).clone();
        let reel = self.stage.reels().nth(page);
        let failed = self
            .stage
            .pages
            .as_ref()
            .and_then(|pages| pages.as_ref().err());
        let said = match (failed, reel) {
            (Some(error), _) => Some(("The film didn\u{2019}t draw".to_owned(), error.clone())),
            (None, Some(reel)) => film.shot_at(self.at).and_then(|ix| {
                let title = match self.comparing {
                    Some(_) => "This take didn\u{2019}t draw".to_owned(),
                    None => format!("Shot {} didn\u{2019}t draw", ix + 1),
                };
                Some((title, reel.trouble(film, ix)?))
            }),
            (None, None) => None,
        };
        div()
            .relative()
            .w(size.width + px(2. * EDGE))
            .h(size.height + px(2. * EDGE))
            .border(px(EDGE))
            .border_color(theme.border)
            .child(div().absolute().inset_0().bg(gpui::black()))
            .children(reel.map(|reel| reel.browser.clone()))
            .children(said.map(|(title, said)| {
                div()
                    .absolute()
                    .inset_0()
                    .bg(theme.bg)
                    .child(bezel::ui::cover::cover())
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(theme.empty_state(icons::glyph::TriangleAlert, title, said))
            }))
    }

    /// A shot as it plays and as its new take does, one to be kept.
    pub(super) fn comparison(&self, films: &[Film], cx: &mut Context<Self>) -> AnyElement {
        let theme = Theme::of(cx).clone();
        let room = gpui::size(
            (self.available.width - px(GAP)) / 2. - px(2. * EDGE),
            self.available.height - px(2. * (ROW + EDGE)),
        );
        let note = self
            .comparing
            .as_ref()
            .and_then(|shot| self.source.read(cx).shot(shot)?.offered())
            .map(|take| take.note.clone())
            .unwrap_or_default();
        let sides = [
            (
                "Before",
                String::new(),
                "Go back to this",
                ButtonStyle::Secondary,
            ),
            ("New", note, "Keep the new shot", ButtonStyle::Prominent),
        ];
        let sides =
            films
                .iter()
                .zip(sides)
                .enumerate()
                .map(|(ix, (film, (name, said, keep, style)))| {
                    let new = ix == 1;
                    let fit = web::fit(film.size, room);
                    div()
                        .w(fit.width + px(2. * EDGE))
                        .flex()
                        .flex_col()
                        .child(
                            div()
                                .h(px(ROW))
                                .flex()
                                .items_center()
                                .gap(px(6.))
                                .text_style(TextStyle::Callout)
                                .child(
                                    div()
                                        .flex_none()
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .child(name),
                                )
                                .child(
                                    div()
                                        .min_w_0()
                                        .truncate()
                                        .text_color(theme.text_muted)
                                        .child(said),
                                ),
                        )
                        .child(self.frame(film, ix, fit, cx))
                        .child(
                            div().h(px(ROW)).flex().items_end().justify_end().child(
                                theme
                                    .button(SharedString::from(keep), style, None)
                                    .id(("film-keep", ix))
                                    .on_click(cx.listener(move |this, _, window, cx| {
                                        this.choose(new, window, cx)
                                    })),
                            ),
                        )
                });
        div()
            .size_full()
            .flex()
            .items_center()
            .justify_center()
            .gap(px(GAP))
            .children(sides.collect::<Vec<_>>())
            .into_any_element()
    }
}

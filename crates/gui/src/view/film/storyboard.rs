//! A film's storyboard: a still of each shot, with its name, its length and
//! what it is for.

use crate::{
    model::previews::{Previews, Saved, Slot},
    view::{
        film::{
            FOOT, FilmView, GUTTER, HEAD,
            reel::{Folder, Reel},
            tracks,
        },
        kit::web,
    },
};
use artifact::{
    film::{Film, Shot},
    project,
};
use bezel::{
    gpui::{
        AnyElement, App, ClickEvent, Context, FontWeight, ObjectFit, RenderImage, Subscription,
        Task, Window, div, img, prelude::*, px,
    },
    theme::{TextStyle, Theme, Typeset as _},
    ui::scroll::{self, Axes},
};
use std::{
    collections::{HashMap, HashSet},
    sync::Arc,
};

/// How far into a shot its still is, in hundredths: past what comes in, and
/// before what goes out.
const AT: u32 = 72;
/// How wide a still is made and read, in pixels.
const WIDTH: u32 = 640;
const GAP: f32 = 12.;
/// Narrower than this the storyboard has a column less.
const NARROW: f32 = 640.;
const RADIUS: f32 = 6.;

/// The stills of a film's shots, by the shot's id.
#[derive(Default)]
pub(super) struct Stills {
    held: HashMap<String, Still>,
    /// Why a still was not made, and of which revision of its shot.
    failed: HashMap<String, (String, String)>,
    capture: Option<Capture>,
}

struct Still {
    revision: String,
    /// `None` until it is read.
    image: Option<Arc<RenderImage>>,
}

/// The page stills are being made on.
struct Capture {
    reel: Reel,
    _redraw: Subscription,
    _task: Task<()>,
}

/// A still to be made.
struct Wanted {
    ix: usize,
    shot: String,
    at: u32,
    slot: Slot,
    revision: String,
}

impl Wanted {
    /// The still of shot `ix`; `None` while it has no page.
    fn of(film: &Film, ix: usize, folder: &Folder) -> Option<Self> {
        let shot = &film.shots[ix];
        let page = shot.take.revision.as_ref()?;
        let (length, size) = (shot.length.min(shot.take.length), shot.take.size);
        Some(Self {
            ix,
            shot: shot.id.clone(),
            at: film.start(ix) + (u64::from(length) * u64::from(AT) / 100) as u32,
            slot: Slot::new(&folder.path.join(shot.dir()), film.size),
            revision: project::version(format!("{page}\n{length}\n{size}").as_bytes()),
        })
    }
}

impl Stills {
    pub(super) fn rest(&mut self) {
        self.capture = None;
    }

    pub(super) fn clear(&mut self, cx: &mut App) {
        for image in self.held.drain().filter_map(|(_, still)| still.image) {
            cx.drop_image(image, None);
        }
    }

    /// The page stills are being made on, in the window but out of sight.
    pub(super) fn host(&self) -> Option<AnyElement> {
        let capture = self.capture.as_ref()?;
        Some(web::host(capture.reel.browser.clone()).into_any_element())
    }

    /// The still of shot `shot`, once it is read.
    pub(super) fn image(&self, shot: &str) -> Option<Arc<RenderImage>> {
        self.held.get(shot)?.image.clone()
    }

    fn hold(&mut self, shot: String, still: Still, cx: &mut App) {
        if let Some(old) = self.held.insert(shot, still).and_then(|still| still.image) {
            cx.drop_image(old, None);
        }
    }
}

impl FilmView {
    pub(super) fn storyboard(
        &mut self,
        film: &Film,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        self.read_stills(film, window, cx);
        let tall = film.size.width <= film.size.height;
        let columns = match (tall, self.available.width >= px(NARROW)) {
            (true, true) => 5,
            (true, false) | (false, true) => 4,
            (false, false) => 3,
        };
        let mut cells = Vec::with_capacity(film.shots.len());
        for ix in 0..film.shots.len() {
            cells.push(self.cell(film, ix, cx).into_any_element());
        }
        scroll::pane("film-storyboard", Axes::Vertical)
            .size_full()
            .child(
                div()
                    .px(px(GUTTER))
                    .pt(px(HEAD))
                    .pb(px(FOOT))
                    .grid()
                    .grid_cols(columns)
                    .gap(px(GAP))
                    .children(cells),
            )
            .into_any_element()
    }

    fn cell(&self, film: &Film, ix: usize, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = Theme::of(cx).clone();
        let shot = &film.shots[ix];
        let selected = self.shot_selected(&shot.id);
        let still = self.stills.image(&shot.id);
        let failed = self.stills.failed.get(&shot.id).map(|(_, said)| said);
        let said = match (&shot.take.revision, failed) {
            (None, _) if film.revisions_loaded => Some("No page yet".to_owned()),
            (_, Some(said)) => Some(said.clone()),
            _ => None,
        };
        self.with_shot_menu(div().id(("film-shot", ix)), shot, cx)
            .min_w_0()
            .flex()
            .flex_col()
            .on_click(cx.listener(move |this, event: &ClickEvent, _, cx| {
                this.pick(ix, event.click_count() > 1, cx)
            }))
            .child(
                div()
                    .w_full()
                    .map(|frame| {
                        let mut frame = frame;
                        frame.style().aspect_ratio =
                            Some(film.size.width as f32 / film.size.height as f32);
                        frame
                    })
                    .overflow_hidden()
                    .rounded(px(RADIUS))
                    .border_2()
                    .border_color(match selected {
                        true => theme.accent,
                        false => theme.border_faint,
                    })
                    .bg(theme.surface_card)
                    .flex()
                    .items_center()
                    .justify_center()
                    .map(|frame| match (said, still) {
                        (Some(said), _) => frame.child(
                            div()
                                .px(px(8.))
                                .text_center()
                                .text_style(TextStyle::Callout)
                                .text_color(theme.text_muted)
                                .child(said),
                        ),
                        (None, Some(still)) => {
                            frame.child(img(still).size_full().object_fit(ObjectFit::Cover))
                        }
                        (None, None) => frame,
                    }),
            )
            .child(
                div()
                    .mt(px(6.))
                    .flex()
                    .gap(px(6.))
                    .items_center()
                    .text_style(TextStyle::Callout)
                    .children(tracks::mark(shot, &theme))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(format!("{} {}", ix + 1, shot.title)),
                    )
                    .child(
                        div()
                            .flex_none()
                            .text_color(theme.text_faint)
                            .child(length(shot)),
                    ),
            )
            .child(
                div()
                    .text_style(TextStyle::Callout)
                    .text_color(theme.text_muted)
                    .child(shot.line.clone()),
            )
    }

    /// Read the stills kept of the film's shots, and make those that are not,
    /// or were made of a shot before it changed.
    pub(super) fn read_stills(&mut self, film: &Film, window: &mut Window, cx: &mut Context<Self>) {
        let Some(folder) = self.folder(cx) else {
            return;
        };
        let mut film = film.clone();
        film.captions.clear();
        let film = &film;
        let mut missing = Vec::new();
        for wanted in (0..film.shots.len()).filter_map(|ix| Wanted::of(film, ix, &folder)) {
            let shot = &wanted.shot;
            let kept = cx
                .global::<Previews>()
                .saved(&wanted.slot)
                .is_some_and(|saved| saved.revision == wanted.revision);
            if !kept {
                let failed = self.stills.failed.get(shot);
                if failed.is_none_or(|(revision, _)| *revision != wanted.revision) {
                    missing.push(wanted);
                }
                continue;
            }
            self.stills.failed.remove(shot);
            let held = self.stills.held.get(shot);
            if held.is_none_or(|still| still.revision != wanted.revision) {
                let (shot, revision) = (shot.clone(), wanted.revision.clone());
                let still = Still {
                    revision: revision.clone(),
                    image: None,
                };
                self.stills.hold(shot.clone(), still, cx);
                let read = Previews::read(cx, wanted.slot, WIDTH);
                cx.spawn(async move |this, cx| {
                    let image = read.await;
                    let _ = this.update(cx, |this, cx| {
                        let held = this.stills.held.get(&shot);
                        if held.is_some_and(|still| still.revision == revision) {
                            this.stills.hold(shot, Still { revision, image }, cx);
                            cx.notify();
                        }
                    });
                })
                .detach();
            }
        }
        if missing.is_empty() || self.stills.capture.is_some() || !film.revisions_loaded {
            return;
        }
        let pinned = (0..film.shots.len())
            .filter_map(|ix| Some(Wanted::of(film, ix, &folder)?.slot))
            .collect();
        match Reel::open(folder, film.size, true, window, cx) {
            Ok(reel) => self.make_stills(reel, film.clone(), missing, pinned, cx),
            Err(error) => {
                for wanted in missing {
                    self.stills
                        .failed
                        .insert(wanted.shot, (wanted.revision, error.clone()));
                }
            }
        }
    }

    fn make_stills(
        &mut self,
        reel: Reel,
        film: Film,
        missing: Vec<Wanted>,
        pinned: HashSet<Slot>,
        cx: &mut Context<Self>,
    ) {
        let page = reel.clone();
        let task = cx.spawn(async move |this, cx| {
            for wanted in missing {
                let made = match page.picture(&film, wanted.ix, wanted.at, WIDTH, cx).await {
                    Ok(image) => {
                        let saved = Saved {
                            revision: wanted.revision.clone(),
                            height: film.size.height,
                        };
                        cx.update(|cx| {
                            Previews::save(cx, wanted.slot, saved, image, pinned.clone())
                        })
                        .await
                    }
                    Err(error) => Err(error),
                };
                let gone = this.update(cx, |this, cx| {
                    if let Err(error) = made {
                        this.stills
                            .failed
                            .insert(wanted.shot, (wanted.revision, error));
                    }
                    cx.notify();
                });
                if gone.is_err() {
                    return;
                }
            }
            let _ = this.update(cx, |this, cx| {
                this.stills.capture = None;
                cx.notify();
            });
        });
        self.stills.capture = Some(Capture {
            _redraw: cx.observe(&reel.browser, |_, _, cx| cx.notify()),
            reel,
            _task: task,
        });
    }
}

/// `4s`, `2.5s`.
fn length(shot: &Shot) -> String {
    format!("{}s", shot.length as f32 / 1000.)
}

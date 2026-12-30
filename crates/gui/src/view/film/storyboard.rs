//! A film's storyboard: a still of each shot, with its name, its length and
//! what it is for, then the files brought into the film.

use crate::{
    model::previews::{Previews, Saved, Slot},
    view::{
        film::{
            FOOT, FilmView, GUTTER, HEAD, Selected,
            clips::{self, Recordings},
            reel::{Folder, Reel},
            tracks,
        },
        kit::web,
    },
};
use artifact::{
    film::{
        Film, Shot,
        media::{File, Kind},
        sound,
    },
    project,
    web::Viewport,
};
use bezel::{
    gpui::{
        AnyElement, App, ClickEvent, Context, Div, FontWeight, MouseButton, MouseDownEvent,
        ObjectFit, RenderImage, SharedString, Subscription, Task, Window, div, img, prelude::*, px,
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
/// Between two sections, and between a section's name and what is in it.
const APART: f32 = 18.;
const UNDER: f32 = 8.;
/// A file's picture: its shape, and the shapes of what fills it, cropped.
/// Others stand whole in it.
const FRAME: f32 = 16. / 9.;
const FILLS: std::ops::Range<f32> = 1.2..2.4;
const WAVE_HEIGHT: f32 = 44.;

/// The stills of a film's shots, by the shot's id, and of its files, by their
/// path from its directory.
#[derive(Default)]
pub(super) struct Stills {
    held: HashMap<String, Still>,
    /// Why a still was not made, and of which revision.
    failed: HashMap<String, (String, String)>,
    capture: Option<Capture>,
}

struct Still {
    revision: String,
    /// How long a recording plays, in milliseconds.
    length: Option<u32>,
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
    /// What it is held by.
    key: String,
    source: Source,
    slot: Slot,
    revision: String,
}

enum Source {
    /// The shot in this place, at this time of the film.
    Shot(usize, u32),
    File(File),
}

impl Wanted {
    /// The still of shot `ix`; `None` while it has no page.
    fn of(film: &Film, ix: usize, folder: &Folder) -> Option<Self> {
        let shot = &film.shots[ix];
        let page = shot.take.revision.as_ref()?;
        let (length, size) = (shot.length.min(shot.take.length), shot.take.size);
        let at = film.start(ix) + (u64::from(length) * u64::from(AT) / 100) as u32;
        Some(Self {
            key: shot.id.clone(),
            source: Source::Shot(ix, at),
            slot: Slot::new(&folder.path.join(shot.dir()), film.size),
            revision: project::version(format!("{page}\n{length}\n{size}").as_bytes()),
        })
    }

    fn of_file(file: &File, folder: &Folder) -> Self {
        Self {
            key: held_by(file),
            slot: Slot::new(&folder.path.join(file.path()), Viewport::default()),
            revision: file.revision.clone(),
            source: Source::File(file.clone()),
        }
    }

    /// Those of `film`'s shots, and with `files` those of its files.
    fn every(film: &Film, files: bool, folder: &Folder) -> Vec<Self> {
        let shots = (0..film.shots.len()).filter_map(|ix| Self::of(film, ix, folder));
        let files = film.media().filter(|_| files);
        shots
            .chain(files.map(|file| Self::of_file(file, folder)))
            .collect()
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
        let theme = Theme::of(cx).clone();
        let tall = film.size.width <= film.size.height;
        let wide = self.available.width >= px(NARROW);
        let columns = match (tall, wide) {
            (true, true) => 5,
            (true, false) | (false, true) => 4,
            (false, false) => 3,
        };
        let grid = |columns| div().grid().grid_cols(columns).gap(px(GAP));
        let shots: Vec<_> = (0..film.shots.len())
            .map(|ix| self.cell(film, ix, &theme, cx).into_any_element())
            .collect();
        let shots = match shots.is_empty() {
            true => div()
                .text_style(TextStyle::Callout)
                .text_color(theme.text_muted)
                .child("None yet. Ask an agent for a film."),
            false => grid(columns).children(shots),
        };
        let mut sections = vec![("Shots", shots)];
        for (name, sounds) in [("Media", false), ("Sound", true)] {
            let files: Vec<_> = film
                .files
                .iter()
                .filter(|file| (file.kind == Kind::Sound) == sounds)
                .map(|file| self.file(film, file, &theme, cx).into_any_element())
                .collect();
            if !files.is_empty() {
                sections.push((name, grid(if wide { 6 } else { 4 }).children(files)));
            }
        }
        // The shots alone have no name over them.
        let named = !film.files.is_empty();
        let sections = sections.into_iter().map(|(name, within)| {
            div()
                .when(named, |section| {
                    section.child(
                        div()
                            .pb(px(UNDER))
                            .text_style(TextStyle::Callout)
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(theme.text_muted)
                            .child(name),
                    )
                })
                .child(within)
        });
        scroll::pane("film-storyboard", Axes::Vertical)
            .size_full()
            .child(
                div()
                    .px(px(GUTTER))
                    .pt(px(HEAD))
                    .pb(px(FOOT))
                    .flex()
                    .flex_col()
                    .gap(px(APART))
                    .children(sections),
            )
            .into_any_element()
    }

    fn cell(
        &self,
        film: &Film,
        ix: usize,
        theme: &Theme,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let shot = &film.shots[ix];
        let still = self.stills.image(&shot.id);
        let failed = self.stills.failed.get(&shot.id).map(|(_, said)| said);
        let said = match (&shot.take.revision, failed) {
            (None, _) if film.revisions_loaded => Some("No page yet".to_owned()),
            (_, Some(said)) => Some(said.clone()),
            _ => None,
        };
        let shape = film.size.width as f32 / film.size.height as f32;
        let frame = shaped(frame(self.shot_selected(&shot.id), theme), shape);
        self.with_shot_menu(div().id(("film-shot", ix)), shot, cx)
            .min_w_0()
            .flex()
            .flex_col()
            .on_click(cx.listener(move |this, event: &ClickEvent, _, cx| {
                this.pick(ix, event.click_count() > 1, cx)
            }))
            .child(match (said, still) {
                (Some(said), _) => frame.child(trouble(said, theme)),
                (None, Some(still)) => {
                    frame.child(img(still).size_full().object_fit(ObjectFit::Cover))
                }
                (None, None) => frame,
            })
            .child(heading(
                format!("{} {}", ix + 1, shot.title),
                Some(length(shot)),
                tracks::mark(shot, theme),
                theme,
            ))
            .child(
                div()
                    .text_style(TextStyle::Callout)
                    .text_color(theme.text_muted)
                    .child(shot.line.clone()),
            )
    }

    /// A file brought into the film, and where the film uses it.
    fn file(
        &self,
        film: &Film,
        file: &File,
        theme: &Theme,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let what = Selected::File(file.name.clone());
        let hung = what.clone();
        let frame = frame(self.selected.as_ref() == Some(&what), theme);
        let (frame, plays) = match file.kind {
            Kind::Sound => {
                let recorded = self.recorded.as_ref();
                let recorded = recorded.and_then(|held| held.file(&file.name));
                let frame = frame.h(px(WAVE_HEIGHT));
                match recorded.map(|held| (held, &held.error)) {
                    Some((_, Some(error))) => (frame.child(trouble(error.clone(), theme)), None),
                    Some((held, None)) => {
                        let length = (held.seconds * 1000.) as u32;
                        let shape = clips::shape(held.clone(), length, theme);
                        let wave = div().size_full().px(px(GAP / 2.)).child(shape);
                        (frame.child(wave), Some(length))
                    }
                    None => (frame, None),
                }
            }
            Kind::Picture | Kind::Recording => {
                let key = held_by(file);
                let frame = shaped(frame, FRAME);
                let failed = self.stills.failed.get(&key).map(|(_, said)| said);
                let still = self.stills.held.get(&key);
                let frame = match (failed, still.and_then(|still| still.image.clone())) {
                    (Some(said), _) => frame.child(trouble(said.clone(), theme)),
                    (None, Some(image)) => {
                        let size = image.size(0);
                        let shape = size.width.0 as f32 / size.height.0.max(1) as f32;
                        let image = img(image).size_full();
                        frame.child(match FILLS.contains(&shape) {
                            true => image.object_fit(ObjectFit::Cover),
                            false => image.p(px(GAP)).object_fit(ObjectFit::Contain),
                        })
                    }
                    (None, None) => frame,
                };
                (frame, still.and_then(|still| still.length))
            }
        };
        div()
            .id(SharedString::from(format!("film-file-{}", file.name)))
            .min_w_0()
            .flex()
            .flex_col()
            .on_click(cx.listener(move |this, _, _, cx| {
                this.selected = Some(what.clone());
                cx.notify();
            }))
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(move |this, event: &MouseDownEvent, window, cx| {
                    this.clip_menu(hung.clone(), event.position, window, cx);
                }),
            )
            .child(frame)
            .child(heading(
                file.name.clone(),
                plays.map(clock),
                None::<Div>,
                theme,
            ))
            .child(
                div()
                    .text_style(TextStyle::Callout)
                    .text_color(theme.text_muted)
                    .truncate()
                    .child(used(film, file)),
            )
    }

    /// Read the stills kept of the film's shots, and with the storyboard shown
    /// those of its files, and make those that are not, or were made before
    /// what they are of changed. Its sound files are listened to with them.
    pub(super) fn read_stills(&mut self, film: &Film, window: &mut Window, cx: &mut Context<Self>) {
        let Some(folder) = self.folder(cx) else {
            return;
        };
        let mut film = film.clone();
        film.captions.clear();
        let film = &film;
        let mut missing = Vec::new();
        for wanted in Wanted::every(film, self.board, &folder) {
            let shot = &wanted.key;
            let kept = cx
                .global::<Previews>()
                .saved(&wanted.slot)
                .filter(|saved| saved.revision == wanted.revision)
                .map(|saved| saved.length);
            let Some(length) = kept else {
                let failed = self.stills.failed.get(shot);
                if failed.is_none_or(|(revision, _)| *revision != wanted.revision) {
                    missing.push(wanted);
                }
                continue;
            };
            self.stills.failed.remove(shot);
            let held = self.stills.held.get(shot);
            if held.is_none_or(|still| still.revision != wanted.revision) {
                let (shot, revision) = (shot.clone(), wanted.revision.clone());
                let still = Still {
                    revision: revision.clone(),
                    length,
                    image: None,
                };
                self.stills.hold(shot.clone(), still, cx);
                let read = Previews::read(cx, wanted.slot, WIDTH);
                cx.spawn(async move |this, cx| {
                    let image = read.await;
                    let _ = this.update(cx, |this, cx| {
                        let held = this.stills.held.get(&shot);
                        if held.is_some_and(|still| still.revision == revision) {
                            let still = Still {
                                revision,
                                length,
                                image,
                            };
                            this.stills.hold(shot, still, cx);
                            cx.notify();
                        }
                    });
                })
                .detach();
            }
        }
        let unheard = self.board
            && film.sound_files().next().is_some()
            && self.recorded.as_ref().is_none_or(|held| !held.covers(film));
        let none = missing.is_empty() && !unheard;
        if none || self.stills.capture.is_some() || !film.revisions_loaded {
            return;
        }
        let pinned = Wanted::every(film, true, &folder);
        let pinned = pinned.into_iter().map(|wanted| wanted.slot).collect();
        match Reel::open(folder, film.size, true, window, cx) {
            Ok(reel) => self.make_stills(reel, film.clone(), missing, unheard, pinned, cx),
            Err(error) => {
                if unheard {
                    self.recorded = Some(Recordings::failed(film, &error));
                }
                for wanted in missing {
                    self.stills
                        .failed
                        .insert(wanted.key, (wanted.revision, error.clone()));
                }
            }
        }
    }

    fn make_stills(
        &mut self,
        reel: Reel,
        film: Film,
        missing: Vec<Wanted>,
        unheard: bool,
        pinned: HashSet<Slot>,
        cx: &mut Context<Self>,
    ) {
        let page = reel.clone();
        let task = cx.spawn(async move |this, cx| {
            for wanted in missing {
                let made = match &wanted.source {
                    Source::Shot(ix, at) => {
                        let picture = page.picture(&film, *ix, *at, WIDTH, cx).await;
                        picture.map(|image| (image, film.size.height, None))
                    }
                    Source::File(file) => {
                        page.still(file, WIDTH, cx).await.map(|(image, length)| {
                            let height = image.size(0).height.0 as u32;
                            (image, height, length)
                        })
                    }
                };
                let made = match made {
                    Ok((image, height, length)) => {
                        let saved = Saved {
                            revision: wanted.revision.clone(),
                            height,
                            length,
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
                            .insert(wanted.key, (wanted.revision, error));
                    }
                    cx.notify();
                });
                if gone.is_err() {
                    return;
                }
            }
            let heard = match unheard {
                true => Some(match page.sounds(&film, cx).await {
                    Ok(files) => Recordings::of(&film, files),
                    Err(error) => Recordings::failed(&film, &error),
                }),
                false => None,
            };
            let _ = this.update(cx, |this, cx| {
                this.recorded = heard.or(this.recorded.take());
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

/// What the still of `file` is held by.
fn held_by(file: &File) -> String {
    file.path().to_string_lossy().into_owned()
}

fn frame(selected: bool, theme: &Theme) -> Div {
    div()
        .w_full()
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
}

/// `frame`, `shape` times as wide as it is tall.
fn shaped(mut frame: Div, shape: f32) -> Div {
    frame.style().aspect_ratio = Some(shape);
    frame
}

/// Why there is no picture, in its place.
fn trouble(said: String, theme: &Theme) -> Div {
    div()
        .px(px(8.))
        .text_center()
        .text_style(TextStyle::Callout)
        .text_color(theme.text_muted)
        .child(said)
}

/// The row under a frame: `mark`, a name, and how long it plays.
fn heading(
    name: String,
    length: Option<String>,
    mark: Option<impl IntoElement>,
    theme: &Theme,
) -> Div {
    div()
        .mt(px(6.))
        .flex()
        .gap(px(6.))
        .items_center()
        .text_style(TextStyle::Callout)
        .children(mark)
        .child(
            div()
                .flex_1()
                .min_w_0()
                .truncate()
                .font_weight(FontWeight::SEMIBOLD)
                .child(name),
        )
        .children(length.map(|length| div().flex_none().text_color(theme.text_faint).child(length)))
}

/// Where `film` uses `file`.
fn used(film: &Film, file: &File) -> String {
    let places = |shots: Vec<&str>| {
        let held = |(ix, shot): (usize, &Shot)| shots.contains(&shot.id.as_str()).then_some(ix + 1);
        numbered(
            &film
                .shots
                .iter()
                .enumerate()
                .filter_map(held)
                .collect::<Vec<_>>(),
        )
    };
    if file.kind != Kind::Sound {
        return match file.shots.is_empty() {
            true => "Not used yet".to_owned(),
            false => format!(
                "In {}",
                places(file.shots.iter().map(String::as_str).collect())
            ),
        };
    }
    let parts: Vec<_> = sound::Kind::ALL
        .into_iter()
        .filter_map(|kind| {
            let of = |sound: &&sound::Sound| sound.kind == kind && sound.file == file.name;
            let mut sounds = film.sounds.iter().filter(of).peekable();
            sounds.peek()?;
            let shots = sounds.filter_map(|sound| sound.shot.as_deref()).collect();
            Some(match kind {
                sound::Kind::Music => "Music".to_owned(),
                sound::Kind::Voice => format!("Voice, {}", places(shots)),
                sound::Kind::Effect => format!("Sound effect, {}", places(shots)),
            })
        })
        .collect();
    match parts.is_empty() {
        true => "Not used yet".to_owned(),
        false => parts.join("; "),
    }
}

/// `shot 3`, `shots 1 and 4`, `shots 1 to 4`.
fn numbered(places: &[usize]) -> String {
    match places {
        [] => "no shot".to_owned(),
        [one] => format!("shot {one}"),
        [first, .., last] if places.len() > 2 && last - first + 1 == places.len() => {
            format!("shots {first} to {last}")
        }
        [before @ .., last] => {
            let before: Vec<_> = before.iter().map(usize::to_string).collect();
            format!("shots {} and {last}", before.join(", "))
        }
    }
}

/// `8.9s`, and `1:42` from a minute on.
fn clock(ms: u32) -> String {
    match ms / 1000 {
        0..60 => tracks::seconds(ms),
        seconds => format!("{}:{:02}", seconds / 60, seconds % 60),
    }
}

/// `4s`, `2.5s`.
fn length(shot: &Shot) -> String {
    format!("{}s", shot.length as f32 / 1000.)
}

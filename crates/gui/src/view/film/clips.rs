//! The tracks under a film's shots: its captions and its sounds, a track for
//! each kind there is any of.

use crate::view::{
    film::{FilmView, Menu, Selected, reel::Recorded, tracks},
    kit::{
        menu::{self, MenuHost as _},
        rename::{NameEvent, NameField},
    },
    window::reach::InWindow as _,
};
use artifact::film::{
    Film,
    caption::Caption,
    sound::{Kind, Sound, SoundChange},
};
use bezel::{
    gpui::{
        self, AnyElement, App, Bounds, ClickEvent, Context, Div, Entity, MouseButton,
        MouseDownEvent, Pixels, Point, Stateful, Subscription, Window, div, prelude::*, px,
        relative,
    },
    icons::Icon,
    theme::{TextStyle, Theme, Typeset as _},
    ui::{
        context_menu::Place,
        icons,
        input::Case,
        menu::Item,
        scroll::{self, Axes},
        tooltip::{Tooltip, TooltipExt as _},
    },
};
use std::{collections::HashMap, ops::Range};

const CAPTIONS_HEIGHT: f32 = 20.;
const VOICE_HEIGHT: f32 = 22.;
const SOUND_HEIGHT: f32 = 18.;
/// Between two tracks.
const GAP: f32 = 4.;
/// The least room to type a caption in.
const TYPING: f32 = 212.;
/// Between two bars of a sound's shape, and how wide one is.
const APART: f32 = 4.;
const BAR: f32 = 2.;
/// The volumes on offer, in hundredths of a file's own level.
const VOLUMES: [u32; 7] = [0, 25, 50, 75, 100, 150, 200];

/// A caption's words being typed.
pub(super) struct Wording {
    caption: String,
    field: Entity<NameField>,
    _events: [Subscription; 2],
}

impl Wording {
    /// Have `film` say what is typed so far.
    pub(super) fn apply(&self, film: &mut Film, cx: &App) {
        let held = film.captions.iter_mut();
        for caption in held.filter(|caption| caption.id == self.caption) {
            caption.words = self.field.read(cx).text(cx).to_string();
        }
    }
}

/// What the files of a film's sounds hold.
pub(super) struct Recordings {
    revision: Option<String>,
    files: HashMap<String, Recorded>,
}

impl Recordings {
    pub(super) fn of(film: &Film, files: HashMap<String, Recorded>) -> Self {
        Self {
            revision: film.sounds_revision.clone(),
            files,
        }
    }

    /// Of the files `film` has, none of which could be read, for `error`.
    pub(super) fn failed(film: &Film, error: &str) -> Self {
        let files = film
            .soundtrack()
            .map(|(sound, _)| &sound.file)
            .chain(film.sound_files().map(|file| &file.name));
        let unread = Recorded {
            error: Some(error.to_owned()),
            ..Recorded::default()
        };
        Self::of(
            film,
            files.map(|file| (file.clone(), unread.clone())).collect(),
        )
    }

    pub(super) fn file(&self, name: &str) -> Option<&Recorded> {
        self.files.get(name)
    }

    /// Whether it is of the files `film` plays, as they are now.
    pub(super) fn covers(&self, film: &Film) -> bool {
        let held = |sound: &Sound| self.files.contains_key(&sound.file);
        self.revision == film.sounds_revision && film.soundtrack().all(|(sound, _)| held(sound))
    }
}

/// `volume` as it is offered.
fn volume(volume: u32) -> String {
    match volume {
        0 => "Off".to_owned(),
        volume => format!("{volume}%"),
    }
}

/// Where a clip on for `on` stands, on a track of `span`.
fn placed(on: &Range<u32>, span: u32) -> Div {
    div()
        .absolute()
        .top_0()
        .bottom_0()
        .left(relative(on.start as f32 / span as f32))
        .w(relative((on.end - on.start) as f32 / span as f32))
        .pr(px(2.))
}

/// The shape of a sound of `recorded` heard for `length` milliseconds from its
/// file's start.
pub(super) fn shape(recorded: Recorded, length: u32, theme: &Theme) -> impl IntoElement + use<> {
    let color = theme.text_faint;
    gpui::canvas(
        |_, _, _| {},
        move |bounds: Bounds<Pixels>, _, window, _| {
            let share = length as f32 / 1000. / recorded.seconds.max(0.001);
            let heard = recorded.peaks.len() as f32 * share.min(1.);
            let bars = (bounds.size.width / px(APART)).floor().max(1.);
            let room = bounds.size.height - px(6.);
            for bar in 0..bars as usize {
                let from = (bar as f32 / bars * heard) as usize;
                let to = (((bar + 1) as f32 / bars * heard).ceil() as usize)
                    .clamp(from + 1, recorded.peaks.len().max(from + 1));
                let peaks = recorded.peaks.get(from..to).unwrap_or_default();
                let peak = peaks.iter().copied().fold(0., f32::max);
                let height = (room * peak).max(px(1.));
                let origin = gpui::point(
                    bounds.origin.x + px(bar as f32 * APART + (APART - BAR) / 2.),
                    bounds.origin.y + (bounds.size.height - height) / 2.,
                );
                window.paint_quad(gpui::fill(
                    Bounds::new(origin, gpui::size(px(BAR), height)),
                    color,
                ));
            }
        },
    )
    .size_full()
}

impl FilmView {
    pub(super) fn rows(&self, film: &Film, span: u32, cx: &mut Context<Self>) -> AnyElement {
        let theme = Theme::of(cx).clone();
        let mut rows = Vec::new();
        let mut row = |glyph: Icon, height: f32, clips: Vec<AnyElement>| {
            if !clips.is_empty() {
                let lane = div().relative().size_full().children(clips);
                rows.push(tracks::track(glyph, height, &theme, lane));
            }
        };
        row(
            icons::multimedia::Captions.into(),
            CAPTIONS_HEIGHT,
            self.captions(film, span, cx),
        );
        for kind in Kind::ALL {
            let (glyph, height): (Icon, _) = match kind {
                Kind::Voice => (icons::multimedia::Mic.into(), VOICE_HEIGHT),
                Kind::Music => (icons::multimedia::Music.into(), SOUND_HEIGHT),
                Kind::Effect => (icons::multimedia::AudioWaveform.into(), SOUND_HEIGHT),
            };
            let clips = film
                .soundtrack()
                .enumerate()
                .filter(|(_, (sound, _))| sound.kind == kind)
                .map(|(ix, (sound, on))| self.sound(sound, on, ix, span, cx))
                .collect();
            row(glyph, height, clips);
        }
        let any = !rows.is_empty();
        scroll::pane("film-clips", Axes::Vertical)
            .flex_initial()
            .min_h_0()
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(GAP))
                    .when(any, |rows| rows.pt(px(GAP)))
                    .pb(px(10.))
                    .children(rows),
            )
            .into_any_element()
    }

    fn captions(&self, film: &Film, span: u32, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let typed = |caption: &Caption| {
            let wording = self.wording.as_ref();
            wording.is_some_and(|wording| wording.caption == caption.id)
        };
        let mut clips: Vec<_> = film
            .captions
            .iter()
            .enumerate()
            .filter_map(|(ix, caption)| Some((ix, caption, film.cue(caption)?)))
            .collect();
        // Over those it is wider than while it is typed in.
        clips.sort_by_key(|(_, caption, _)| typed(caption));
        clips
            .into_iter()
            .map(|(ix, caption, on)| {
                let field = self.wording.as_ref().filter(|_| typed(caption));
                let field = field.map(|wording| wording.field.clone());
                self.caption(caption, field, on, ix, span, cx)
            })
            .collect()
    }

    fn caption(
        &self,
        caption: &Caption,
        field: Option<Entity<NameField>>,
        on: Range<u32>,
        ix: usize,
        span: u32,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let theme = Theme::of(cx).clone();
        let what = Selected::Caption(caption.id.clone());
        let clip = |lit: bool| {
            let clip = self.body(("film-caption", ix), lit, false, &theme);
            clip.px(px(5.)).text_style(TextStyle::Caption)
        };
        let place = placed(&on, span);
        if let Some(field) = field {
            let typing = clip(true).bg(theme.surface_card).child(field);
            return place.min_w(px(TYPING)).child(typing).into_any_element();
        }
        let id = caption.id.clone();
        let clip = clip(self.selected.as_ref() == Some(&what))
            .child(div().min_w_0().truncate().child(caption.words.clone()));
        let clip = self.pressed(clip, what, span, cx).on_click(cx.listener(
            move |this, event: &ClickEvent, window, cx| {
                if event.click_count() == 2 {
                    this.word(&id, window, cx);
                }
            },
        ));
        place.child(clip).into_any_element()
    }

    fn sound(
        &self,
        sound: &Sound,
        mut on: Range<u32>,
        ix: usize,
        span: u32,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let theme = Theme::of(cx).clone();
        let what = Selected::Sound(sound.id.clone());
        let recorded = self
            .recorded
            .as_ref()
            .and_then(|held| held.file(&sound.file));
        let failed = recorded.and_then(|recorded| recorded.error.clone());
        let recorded = recorded.filter(|_| failed.is_none());
        if let Some(recorded) = recorded {
            let length = (recorded.seconds * 1000.) as u32;
            on.end = on.end.min(on.start + length.max(1));
        }
        let said = failed.clone().unwrap_or_else(|| match sound.volume {
            100 => sound.file.clone(),
            level => format!("{}, {}", sound.file, volume(level)),
        });
        let lit = self.selected.as_ref() == Some(&what);
        let clip = self
            .body(("film-sound", ix), lit, failed.is_some(), &theme)
            .with_tooltip(move |window, cx| Tooltip::text(said.clone(), window, cx))
            .children(recorded.map(|recorded| {
                let shape = shape(recorded.clone(), on.end - on.start, &theme);
                let level = sound.volume.min(100) as f32 / 100.;
                div().size_full().opacity(0.35 + 0.65 * level).child(shape)
            }));
        let clip = self.pressed(clip, what, span, cx);
        placed(&on, span).child(clip).into_any_element()
    }

    fn body(
        &self,
        id: (&'static str, usize),
        lit: bool,
        failed: bool,
        theme: &Theme,
    ) -> Stateful<Div> {
        div()
            .id(id)
            .size_full()
            .rounded(px(5.))
            .overflow_hidden()
            .border_1()
            .border_color(match (lit, failed) {
                (true, _) => theme.accent,
                (false, true) => theme.danger,
                (false, false) => gpui::transparent_black(),
            })
            .bg(theme.ink(0.055))
            .flex()
            .items_center()
    }

    /// `clip`, which selects `what` and goes to where it is pressed, and hangs
    /// its menu.
    fn pressed(
        &self,
        clip: Stateful<Div>,
        what: Selected,
        span: u32,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let hung = what.clone();
        clip.on_mouse_down(
            MouseButton::Left,
            cx.listener(move |this, event: &MouseDownEvent, _, cx| {
                this.stage.unmark(cx);
                this.seek(this.time_at(event.position, span), cx);
                this.selected = Some(what.clone());
            }),
        )
        .on_mouse_down(
            MouseButton::Right,
            cx.listener(move |this, event: &MouseDownEvent, window, cx| {
                this.clip_menu(hung.clone(), event.position, window, cx);
            }),
        )
    }

    /// The menu of a caption, a sound or a file.
    pub(super) fn clip_menu(
        &mut self,
        what: Selected,
        at: Point<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.stage.unmark(cx);
        self.selected = Some(what.clone());
        let film = self.source.read(cx);
        let (first, last) = match what {
            Selected::Caption(id) => (
                Some(menu::row(
                    Item::action("Edit Words").with_icon(icons::text::Pencil),
                    move |this: &mut Self, window, cx| this.word(&id, window, cx),
                )),
                "Remove",
            ),
            Selected::Sound(id) => {
                let Some(sound) = film.sound(&id) else {
                    return;
                };
                let now = sound.volume;
                let rows = VOLUMES.map(|level| {
                    let id = id.clone();
                    menu::row(
                        Item::action(volume(level)).checked(level == now),
                        move |this: &mut Self, window, cx| {
                            this.set_volume(id.clone(), level, window, cx)
                        },
                    )
                });
                let volume = menu::submenu(
                    menu::set_to("Volume", Some(volume(now).into())),
                    icons::multimedia::Volume2,
                    rows.into(),
                );
                (Some(volume), "Remove")
            }
            Selected::File(_) => (None, "Delete"),
            Selected::Shot(_) | Selected::Element(_) => return,
        };
        let first = first
            .into_iter()
            .flat_map(|first| [first, menu::row(Item::Separator, |_: &mut Self, _, _| {})]);
        let last = menu::row(
            Item::action(last).with_icon(icons::files::Trash),
            |this: &mut Self, window, cx| this.remove(window, cx),
        );
        let rows = first.chain([last]).collect();
        self.toggle_menu(Menu::Clip, Place::At(at), |_, _, _| rows, window, cx);
    }

    fn set_volume(&mut self, id: String, level: u32, window: &mut Window, cx: &mut Context<Self>) {
        let entry = self.entry.clone();
        let change = SoundChange {
            volume: Some(level),
            ..SoundChange::default()
        };
        self.defer_window(window, cx, move |root, _, cx| {
            root.workspace.update(cx, |workspace, cx| {
                workspace.change_sound(&entry, id, change, cx)
            });
        });
    }

    /// Type caption `id`'s words where they stand.
    fn word(&mut self, id: &str, window: &mut Window, cx: &mut Context<Self>) {
        let film = self.source.read(cx);
        let Some(caption) = film.captions.iter().find(|caption| caption.id == id) else {
            return;
        };
        let words = caption.words.clone();
        let on = film.cue(caption);
        self.pause();
        // On the picture, to be seen as it changes.
        if let Some(on) = on.filter(|on| !on.contains(&self.at)) {
            self.seek(on.start, cx);
        }
        let field = cx.new(|cx| NameField::styled("Words", TextStyle::Caption, cx));
        field.update(cx, |field, cx| field.start(words, Case::Mixed, window, cx));
        let events = [
            cx.observe(&field, |_, _, cx| cx.notify()),
            cx.subscribe_in(&field, window, |this, _, event: &NameEvent, window, cx| {
                let Some(wording) = this.wording.take() else {
                    return;
                };
                if let NameEvent::Named(words) = event {
                    this.say(wording.caption, words.clone(), window, cx);
                }
                window.focus(&this.focus, cx);
                cx.notify();
            }),
        ];
        self.wording = Some(Wording {
            caption: id.to_owned(),
            field,
            _events: events,
        });
        cx.notify();
    }

    /// Have caption `id` say `words`, or take it out where they are empty.
    fn say(&mut self, id: String, words: String, window: &mut Window, cx: &mut Context<Self>) {
        // Drawn with them until the runtime's answer has them.
        self.source
            .update(cx, |film, _| film.word_caption(&id, &words));
        let entry = self.entry.clone();
        self.defer_window(window, cx, move |root, _, cx| {
            root.workspace.update(cx, |workspace, cx| {
                workspace.word_caption(&entry, id, words, cx)
            });
        });
    }

    /// Take the selected caption or sound out of the film, or ask whether to
    /// delete the selected file.
    pub(super) fn remove(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        match self.selected.take() {
            Some(Selected::Caption(id)) => self.say(id, String::new(), window, cx),
            Some(Selected::Sound(id)) => {
                let entry = self.entry.clone();
                self.defer_window(window, cx, move |root, _, cx| {
                    root.workspace
                        .update(cx, |workspace, cx| workspace.remove_sound(&entry, id, cx));
                });
            }
            Some(Selected::File(name)) => {
                self.selected = Some(Selected::File(name.clone()));
                let entry = self.entry.clone();
                self.defer_window(window, cx, move |root, window, cx| {
                    root.ask_delete_film_file(entry, &name, window, cx)
                });
            }
            held => {
                self.selected = held;
                cx.propagate();
            }
        }
        cx.notify();
    }
}

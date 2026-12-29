//! A film in a pane: its picture, played, or its storyboard, over a bar.

use crate::{
    model::{
        host::Answered as _,
        previews::Previews,
        workspace::{Entry, Workspace},
    },
    view::{
        film::{
            export::Exporting,
            reel::{Folder, Reel},
            storyboard::Stills,
        },
        kit::{
            layout,
            menu::MenuHost,
            web::{self, ViewportLook as _},
        },
        window::{
            reach::InWindow,
            root::{Cydonia, NewFilm},
        },
    },
};
use artifact::{film::Film, web::Viewport};
use bezel::{
    gpui::{
        self, AnyElement, App, Context, DragMoveEvent, Empty, Entity, FocusHandle, Focusable,
        KeyBinding, MouseButton, MouseDownEvent, Pixels, Render, Size, Subscription, Task,
        WeakEntity, Window, actions, div, prelude::*, px, relative,
    },
    theme::{TextStyle, Theme, Typeset as _},
    ui::{
        context_menu::{ContextMenu, Place},
        icons,
        input::KEY_CONTEXT,
        tooltip::{Tooltip, TooltipExt as _},
        widgets::{self, ButtonStyle, Buttons as _, Content as _, Controls as _, SliderDrag},
    },
};
use std::{rc::Rc, time::Instant};

mod export;
#[cfg(not(target_os = "linux"))]
mod frames;
mod reel;
mod storyboard;

const CONTEXT: &str = "Film";
/// A frame at 30 a second, in milliseconds.
const FRAME: u32 = 33;
const BAR_HEIGHT: f32 = 36.;
/// The space around the picture.
const GUTTER: f32 = 16.;
/// Wide enough for the longest film's clock, so that what is after it holds
/// still.
const CLOCK_WIDTH: f32 = 116.;
const LINE: &str = "film-line";

actions!(film_view, [PlayPause, PreviousFrame, NextFrame]);

pub(crate) fn bindings() -> Vec<KeyBinding> {
    let predicate = format!("{CONTEXT} && !{KEY_CONTEXT}");
    let predicate = Some(predicate.as_str());
    vec![
        KeyBinding::new("space", PlayPause, predicate),
        KeyBinding::new("left", PreviousFrame, predicate),
        KeyBinding::new("right", NextFrame, predicate),
    ]
}

pub(crate) struct FilmView {
    pub(crate) entry: Entry,
    source: Entity<Film>,
    root: WeakEntity<Cydonia>,
    workspace: Entity<Workspace>,
    focus: FocusHandle,
    menu: ContextMenu<Self, ()>,
    /// Where in the film it is, in milliseconds.
    at: u32,
    playing: Option<Playing>,
    /// Whether the storyboard is shown in the picture's place.
    board: bool,
    /// The storyboard's selected shot, by its id.
    selected: Option<String>,
    page: Option<Result<(Reel, Subscription), String>>,
    /// What the page was last asked to show.
    asked: Option<Asked>,
    drawing: Option<Task<()>>,
    stills: Stills,
    exporting: Option<Exporting>,
    available: Size<Pixels>,
}

/// A film playing on from a time.
struct Playing {
    from: u32,
    /// When the page started; `None` until the first frame is drawn.
    began: Option<Instant>,
}

#[derive(PartialEq)]
struct Asked {
    film: String,
    at: u32,
    playing: bool,
}

impl Cydonia {
    pub(crate) fn new_film_action(
        &mut self,
        _: &NewFilm,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(project) = self.workspace.read(cx).active {
            self.new_film(project, window, cx);
        }
    }

    pub(crate) fn new_film(&mut self, project: usize, window: &mut Window, cx: &mut Context<Self>) {
        self.commit(cx);
        self.select_project(project, cx);
        self.workspace
            .update(cx, |workspace, cx| workspace.new_film(project, cx))
            .answered_in(self, window, cx, |this, made, window, cx| match made {
                Ok(member) => this.land_member(member, window, cx),
                Err(error) => this.show_error("Cannot create film".into(), error, window, cx),
            })
            .detach();
    }
}

/// A time of a film as its clock shows it: `0:08.6`.
fn clock(ms: u32) -> String {
    let tenths = ms / 100;
    format!("{}:{:02}.{}", tenths / 600, tenths / 10 % 60, tenths % 10)
}

impl FilmView {
    pub(crate) fn new(
        entry: Entry,
        source: Entity<Film>,
        root: WeakEntity<Cydonia>,
        workspace: Entity<Workspace>,
        cx: &mut Context<Self>,
    ) -> Self {
        cx.observe(&source, |this, _, cx| {
            if matches!(this.page, Some(Err(_))) {
                this.page = None;
                this.asked = None;
            }
            cx.notify();
        })
        .detach();
        cx.on_release(|this: &mut Self, cx| this.stills.clear(cx))
            .detach();
        cx.global_mut::<Previews>().load();
        Self {
            entry,
            source,
            root,
            workspace,
            focus: cx.focus_handle(),
            menu: ContextMenu::default(),
            at: 0,
            playing: None,
            board: false,
            selected: None,
            page: None,
            asked: None,
            drawing: None,
            stills: Stills::default(),
            exporting: None,
            available: Size::default(),
        }
    }

    /// Stop its pages. They start again the next time it is drawn.
    pub(crate) fn park(&mut self) {
        self.pause();
        self.page = None;
        self.asked = None;
        self.drawing = None;
        self.stills.rest();
    }

    /// Where the film's files are; `None` once its project is closed.
    fn folder(&self, cx: &App) -> Option<Folder> {
        Folder::of(&self.entry, self.workspace.read(cx))
    }

    /// Where the film is now.
    fn position(&self) -> u32 {
        match &self.playing {
            Some(Playing {
                from,
                began: Some(began),
            }) => from.saturating_add(began.elapsed().as_millis() as u32),
            Some(Playing { from, began: None }) => *from,
            None => self.at,
        }
    }

    fn pause(&mut self) {
        self.at = self.position();
        self.playing = None;
    }

    fn play_pause(&mut self, cx: &mut Context<Self>) {
        let length = self.source.read(cx).length();
        if length == 0 {
            return;
        }
        if self.playing.is_some() {
            self.pause();
        } else {
            self.board = false;
            let ended = self.at + FRAME >= length;
            self.playing = Some(Playing {
                from: if ended { 0 } else { self.at },
                began: None,
            });
        }
        cx.notify();
    }

    fn seek(&mut self, at: u32, cx: &mut Context<Self>) {
        self.playing = None;
        self.at = at.min(self.source.read(cx).length().saturating_sub(1));
        cx.notify();
    }

    fn step(&mut self, by: i64, cx: &mut Context<Self>) {
        self.pause();
        let at = i64::from(self.at) + by * i64::from(FRAME);
        self.seek(at.clamp(0, i64::from(u32::MAX)) as u32, cx);
    }

    fn toggle_board(&mut self, cx: &mut Context<Self>) {
        self.pause();
        self.board = !self.board;
        cx.notify();
    }

    /// Select shot `ix` in the storyboard, or with `open` show it in the film.
    fn pick(&mut self, ix: usize, open: bool, cx: &mut Context<Self>) {
        let film = self.source.read(cx);
        let Some(shot) = film.shots.get(ix) else {
            return;
        };
        let start = film.start(ix);
        self.selected = Some(shot.id.clone());
        self.board = !open;
        self.seek(start, cx);
    }

    fn choose_size(&mut self, size: Viewport, window: &mut Window, cx: &mut Context<Self>) {
        let entry = self.entry.clone();
        self.defer_window(window, cx, move |root, _, cx| {
            root.workspace.update(cx, |workspace, cx| {
                workspace.set_film_size(&entry, size, cx)
            });
        });
    }

    /// Have the page show what the view is on.
    fn draw(&mut self, film: &Film, window: &mut Window, cx: &mut Context<Self>) {
        let size = film.size;
        let page = self.page.take().unwrap_or_else(|| {
            let folder = self
                .folder(cx)
                .ok_or_else(|| "The film's project is closed".to_owned())?;
            let reel = Reel::open(folder, size, false, window, cx)?;
            // Drawn again as the page changes: it is put in the window by the
            // paint after it is built, and answers no script before that.
            let redraw = cx.observe(&reel.browser, |_, _, cx| cx.notify());
            Ok((reel, redraw))
        });
        let page = page.and_then(|(reel, redraw)| {
            reel.present(size, window, cx)?;
            Ok((reel, redraw))
        });
        if let Ok((reel, _)) = &page {
            let reel = reel.clone();
            self.ask(reel, film, cx);
        }
        self.page = Some(page);
    }

    fn ask(&mut self, reel: Reel, film: &Film, cx: &mut Context<Self>) {
        let spec = reel.spec(film);
        // Played on from where it is once the film changes under it.
        if self.asked.as_ref().is_some_and(|asked| asked.film != spec) && self.playing.is_some() {
            self.playing = Some(Playing {
                from: self.position(),
                began: None,
            });
        }
        let asked = Asked {
            film: spec,
            at: self
                .playing
                .as_ref()
                .map_or(self.at, |playing| playing.from),
            playing: self.playing.is_some(),
        };
        if self.asked.as_ref() == Some(&asked) {
            return;
        }
        let (at, playing, film) = (asked.at, asked.playing, film.clone());
        self.asked = Some(asked);
        self.drawing = Some(cx.spawn(async move |this, cx| {
            let mut drawn = reel.show(&film, at, false, cx).await;
            if drawn.is_ok() && playing {
                drawn = reel.play(at, cx).await;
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
                        this.page = Some(Err(error));
                    }
                }
                cx.notify();
            });
        }));
    }

    /// The picture, with why its shot did not draw over it.
    fn picture(&self, film: &Film, cx: &mut Context<Self>) -> AnyElement {
        let theme = Theme::of(cx).clone();
        let fit = web::fit(film.size, self.available);
        let (page, trouble) = match &self.page {
            Some(Ok((reel, _))) => {
                let ix = film.shot_at(self.at);
                let trouble = ix.and_then(|ix| Some((ix, reel.trouble(film, ix)?)));
                (Some(reel.browser.clone()), trouble)
            }
            _ => (None, None),
        };
        let trouble = match (&self.page, trouble) {
            (Some(Err(error)), _) => Some(("The film didn't draw".to_owned(), error.clone())),
            (_, Some((ix, said))) => Some((format!("Shot {} didn't draw", ix + 1), said)),
            _ => None,
        };
        div()
            .size_full()
            .flex()
            .items_center()
            .justify_center()
            .child(
                div()
                    .id("film-picture")
                    .relative()
                    .w(fit.width)
                    .h(fit.height)
                    .bg(gpui::black())
                    .children(page)
                    .children(trouble.map(|(title, said)| {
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
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(|this, _: &MouseDownEvent, _, cx| {
                            if this.playing.is_some() {
                                this.pause();
                                cx.notify();
                            }
                        }),
                    ),
            )
            .into_any_element()
    }

    fn bar(&mut self, film: &Film, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let theme = Theme::of(cx).clone();
        let length = film.length();
        let row = layout::sheet(div(), &theme)
            .relative()
            .rounded_t(px(Theme::control_radius()))
            .flex_none()
            .h(px(BAR_HEIGHT))
            .px(px(8.))
            .flex()
            .items_center()
            .gap(px(6.));
        if let Some(exporting) = &self.exporting {
            return row.children(exporting.bar(&theme, cx)).into_any_element();
        }
        let row = match film.shots.is_empty() {
            true => row.child(div().flex_1()),
            false => row
                .child(
                    theme
                        .icon_button(
                            match self.playing {
                                Some(_) => icons::multimedia::Pause,
                                None => icons::multimedia::Play,
                            },
                            ButtonStyle::Ghost,
                            None,
                        )
                        .id("film-play")
                        .with_tooltip(|window, cx| {
                            Tooltip::with_keystroke("Play or pause", "space", window, cx)
                        })
                        .on_click(cx.listener(|this, _, _, cx| this.play_pause(cx))),
                )
                .child(
                    div()
                        .flex_none()
                        .w(px(CLOCK_WIDTH))
                        .text_style(TextStyle::Callout)
                        .text_color(theme.text_muted)
                        .flex()
                        .gap(px(4.))
                        .child(div().text_color(theme.text).child(clock(self.at)))
                        .child(format!("/ {}", clock(length))),
                )
                .child(self.line(film, cx))
                .child(
                    match self.board {
                        true => theme.tinted_icon_button(icons::glyph::LayoutGrid, theme.accent),
                        false => {
                            theme.icon_button(icons::glyph::LayoutGrid, ButtonStyle::Ghost, None)
                        }
                    }
                    .id("film-storyboard")
                    .with_tooltip(|window, cx| Tooltip::text("Storyboard", window, cx))
                    .on_click(cx.listener(|this, _, _, cx| this.toggle_board(cx))),
                ),
        };
        let size = film.size;
        let button = theme
            .icon_button(size.icon(), ButtonStyle::Ghost, None)
            .id("film-size")
            .with_tooltip(|window, cx| Tooltip::text("Film size", window, cx))
            .on_click(cx.listener(move |this, _, window, cx| {
                this.toggle_menu(
                    (),
                    Place::AboveEnd,
                    move |_, _, _| {
                        web::size_rows(
                            &Viewport::FILMS,
                            Some(size),
                            false,
                            &Rc::new(Self::choose_size),
                        )
                    },
                    window,
                    cx,
                )
            }));
        row.child(
            div()
                .relative()
                .flex_none()
                .child(self.menu_trigger(button, (), cx))
                .children(self.menu_here(&(), "film-size-menu", window, cx)),
        )
        .into_any_element()
    }

    /// Where the film is, on a line of its length, with the shots that did not
    /// draw marked on it.
    fn line(&self, film: &Film, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = Theme::of(cx).clone();
        let length = film.length().max(1);
        let share = move |ms: u32| ms as f32 / length as f32;
        let failed: Vec<_> = match &self.page {
            Some(Ok((reel, _))) => (0..film.shots.len())
                .filter(|&ix| reel.trouble(film, ix).is_some())
                .map(|ix| {
                    div()
                        .absolute()
                        .top(px(6.))
                        .h(px(4.))
                        .rounded_full()
                        .left(relative(share(film.start(ix))))
                        .w(relative(share(film.shots[ix].length)))
                        .bg(theme.danger)
                })
                .collect(),
            _ => Vec::new(),
        };
        let bounds = Rc::new(std::cell::Cell::new(gpui::Bounds::default()));
        let measured = bounds.clone();
        div()
            .id(LINE)
            .relative()
            .flex_1()
            .min_w_0()
            .mx(px(10.))
            .child(
                gpui::canvas(move |at, _, _| measured.set(at), |_, _, _, _| {})
                    .absolute()
                    .inset_0(),
            )
            .children(failed)
            .child(theme.slider(share(self.at)))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, event: &MouseDownEvent, _, cx| {
                    let at = widgets::axis_fraction(
                        event.position,
                        bounds.get(),
                        gpui::Axis::Horizontal,
                        0.,
                    );
                    this.seek((at * length as f32) as u32, cx);
                }),
            )
            .on_drag(SliderDrag(LINE.into()), |_, _, _, cx| cx.new(|_| Empty))
            .on_drag_move(
                cx.listener(move |this, event: &DragMoveEvent<SliderDrag>, _, cx| {
                    if let Some(at) = widgets::slider_fraction(event, LINE, cx) {
                        this.seek((at * length as f32) as u32, cx);
                    }
                }),
            )
    }
}

impl MenuHost for FilmView {
    type Key = ();

    fn menu(&self) -> &ContextMenu<Self, ()> {
        &self.menu
    }

    fn menu_mut(&mut self) -> &mut ContextMenu<Self, ()> {
        &mut self.menu
    }
}

impl InWindow for FilmView {
    fn root(&self) -> &WeakEntity<Cydonia> {
        &self.root
    }
}

impl Focusable for FilmView {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl Render for FilmView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let film = self.source.read(cx).clone();
        if !film.revisions_loaded {
            let entry = self.entry.clone();
            self.defer_window(window, cx, move |root, _, cx| {
                root.workspace
                    .update(cx, |workspace, cx| workspace.load_film(&entry, cx));
            });
        }
        let length = film.length();
        let position = self.position();
        if position >= length {
            self.playing = None;
        }
        self.at = position.min(length.saturating_sub(1));
        if self.playing.is_some() {
            window.request_animation_frame();
        }
        let theme = Theme::of(cx).clone();
        let owner = cx.entity().downgrade();
        let measure = gpui::canvas(
            |bounds, _, _| bounds.size,
            move |_, size, window, cx| {
                window.defer(cx, move |_, cx| {
                    let _ = owner.update(cx, |this, cx| {
                        if this.available != size {
                            this.available = size;
                            cx.notify();
                        }
                    });
                });
            },
        )
        .absolute()
        .inset_0();
        let empty = film.shots.is_empty();
        let body = if empty {
            self.page = None;
            theme
                .empty_state(
                    icons::multimedia::Clapperboard,
                    "No shots yet",
                    "Ask an agent for a film in a session",
                )
                .size_full()
                .into_any_element()
        } else if self.board {
            self.storyboard(&film, window, cx)
        } else {
            if film.revisions_loaded {
                self.draw(&film, window, cx);
            }
            self.picture(&film, cx)
        };
        let boxed = !empty && !self.board;
        div()
            .size_full()
            .min_h_0()
            .flex()
            .flex_col()
            .track_focus(&self.focus)
            .key_context(CONTEXT)
            .on_action(cx.listener(|this, _: &PlayPause, _, cx| this.play_pause(cx)))
            .on_action(cx.listener(|this, _: &PreviousFrame, _, cx| this.step(-1, cx)))
            .on_action(cx.listener(|this, _: &NextFrame, _, cx| this.step(1, cx)))
            .child(
                div()
                    .flex_1()
                    .min_h_0()
                    .bg(theme.ink(0.035))
                    .when(boxed, |view| view.p(px(GUTTER)))
                    .child(
                        div()
                            .relative()
                            .size_full()
                            .overflow_hidden()
                            .child(measure)
                            .child(body)
                            .children(self.stills.host()),
                    ),
            )
            .child(self.bar(&film, window, cx))
    }
}

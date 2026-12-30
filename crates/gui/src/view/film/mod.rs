//! A film in a pane: its picture, played, or its storyboard, under the
//! controls that float over it.

use crate::{
    model::{
        host::Answered as _,
        previews::Previews,
        workspace::{Entry, Workspace},
    },
    view::{
        detail,
        film::{
            clips::{Recordings, Wording},
            export::Exports,
            reel::{Element, Folder},
            stage::Stage,
            storyboard::Stills,
            tracks::Trim,
        },
        kit::{canvas, layout, menu::MenuHost, web},
        window::{
            reach::InWindow,
            root::{Cydonia, NewFilm},
        },
    },
};
use artifact::{film::Film, web::Viewport};
use bezel::{
    gpui::{
        self, App, Bounds, Context, Div, DragMoveEvent, Empty, Entity, ExternalPaths, FocusHandle,
        Focusable, KeyBinding, MouseButton, MouseDownEvent, Pixels, Render, Size, WeakEntity,
        Window, actions, div, prelude::*, px, relative,
    },
    theme::{Glass, SurfaceStyle, TextStyle, Theme, Typeset as _},
    ui::{
        context_menu::{ContextMenu, Place},
        drag, icons,
        input::KEY_CONTEXT,
        surface,
        tooltip::{Tooltip, TooltipExt as _},
        widgets::{self, ButtonStyle, Buttons as _, Content as _, Controls as _, SliderDrag},
    },
};
use std::{cell::Cell, collections::HashSet, rc::Rc, time::Instant};

mod clips;
mod export;
#[cfg(not(target_os = "linux"))]
mod frames;
mod reel;
mod stage;
mod storyboard;
mod tracks;

const CONTEXT: &str = "Film";
/// A frame at 30 a second, in milliseconds.
const FRAME: u32 = 33;
const GUTTER: f32 = 16.;
/// Between the player and the pane's edges.
const DOCK_INSET: f32 = 12.;
const DOCK_WIDTH: f32 = 560.;
/// What the controls over and under the picture take. A web view that a
/// control's glass overlaps is drawn as a still.
const HEAD: f32 = GUTTER + canvas::TOOL_ROW_HEIGHT + 12.;
const FOOT: f32 = DOCK_INSET + canvas::TOOL_ROW_HEIGHT + 12.;
/// Wide enough for the longest film's clock, so that what is after it holds
/// still.
const CLOCK_WIDTH: f32 = 120.;
/// The most of the pane the tracks take.
const SHEET: f32 = 0.4;
const LINE: &str = "film-line";

actions!(
    film_view,
    [PlayPause, PreviousFrame, NextFrame, Dismiss, Remove]
);

pub(crate) fn bindings() -> Vec<KeyBinding> {
    let predicate = format!("{CONTEXT} && !{KEY_CONTEXT}");
    let predicate = Some(predicate.as_str());
    vec![
        KeyBinding::new("space", PlayPause, predicate),
        KeyBinding::new("left", PreviousFrame, predicate),
        KeyBinding::new("right", NextFrame, predicate),
        KeyBinding::new("escape", Dismiss, predicate),
        KeyBinding::new("backspace", Remove, predicate),
        KeyBinding::new("delete", Remove, predicate),
    ]
}

pub(crate) struct FilmView {
    pub(crate) entry: Entry,
    source: Entity<Film>,
    root: WeakEntity<Cydonia>,
    workspace: Entity<Workspace>,
    focus: FocusHandle,
    menu: ContextMenu<Self, Menu>,
    /// Where in the film it is, in milliseconds.
    at: u32,
    playing: Option<Playing>,
    /// Whether the storyboard is shown in the picture's place.
    board: bool,
    selected: Option<Selected>,
    /// Whether the tracks are shown, at the pane's foot.
    open: bool,
    /// The shot whose two takes are shown in the picture's place, by its id.
    comparing: Option<String>,
    /// The takes offered that have been shown beside the old, by their ids.
    seen: HashSet<String>,
    stage: Stage,
    trim: Option<Trim>,
    wording: Option<Wording>,
    recorded: Option<Recordings>,
    order: drag::Domain<(), String>,
    /// Where the tracks are drawn, in the window.
    lane: Rc<Cell<Bounds<Pixels>>>,
    stills: Stills,
    /// Whether the film's files were read since the view was made.
    read: bool,
    available: Size<Pixels>,
}

/// The one thing selected in a film.
#[derive(Clone, PartialEq)]
enum Selected {
    Shot(String),
    /// Something in the picture.
    Element(Element),
    Caption(String),
    Sound(String),
    /// A file brought into the film, by its name.
    File(String),
}

/// Which of the view's menus is up.
#[derive(Clone, PartialEq)]
pub(crate) enum Menu {
    Size,
    /// A clip's, where it was pressed.
    Clip,
}

/// A film playing on from a time.
struct Playing {
    from: u32,
    /// Counts up each time a comparison starts over.
    lap: u32,
    /// When the page started; `None` until the first frame is drawn.
    began: Option<Instant>,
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
            this.stage.retry();
            this.settle_offers(cx);
            this.settle_files(cx);
            cx.notify();
        })
        .detach();
        cx.observe_global::<Exports>(|_, cx| cx.notify()).detach();
        cx.on_release(|this: &mut Self, cx| this.stills.clear(cx))
            .detach();
        cx.global_mut::<Previews>().load();
        let mut this = Self {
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
            open: false,
            comparing: None,
            seen: HashSet::new(),
            stage: Stage::default(),
            trim: None,
            order: drag::Domain::with_ghost(|_, _, _| {
                drag::ghost_label("film-shot-ghost", "Move shot").into_any_element()
            }),
            lane: Rc::default(),
            wording: None,
            recorded: None,
            stills: Stills::default(),
            read: false,
            available: Size::default(),
        };
        this.settle_offers(cx);
        this.settle_files(cx);
        this
    }

    /// Stop its pages. They start again the next time it is drawn.
    pub(crate) fn park(&mut self) {
        self.pause();
        self.stage = Stage::default();
        self.stills.rest();
    }

    /// Where the film's files are; `None` once its project is closed.
    fn folder(&self, cx: &App) -> Option<Folder> {
        Folder::of(&self.entry, self.workspace.read(cx))
    }

    /// What is on screen: the film, or a shot's two takes side by side.
    fn shown(&self, cx: &App) -> Vec<Film> {
        let film = self.source.read(cx);
        if let Some(takes) = self.comparing.as_ref().and_then(|shot| film.compared(shot)) {
            return takes.into();
        }
        let mut film = film.clone();
        if let Some(trim) = &self.trim {
            trim.apply(&mut film);
        }
        if let Some(wording) = &self.wording {
            wording.apply(&mut film, cx);
        }
        vec![film]
    }

    /// How long what is on screen plays, in milliseconds.
    fn length(&self, cx: &App) -> u32 {
        self.shown(cx).first().map_or(0, Film::length)
    }

    /// Where the film itself is, a comparison's shot counted from its start.
    fn film_time(&self, cx: &App) -> u32 {
        let film = self.source.read(cx);
        let start = self.comparing.as_ref().map_or(0, |shot| {
            let ix = film.shots.iter().position(|held| held.id == *shot);
            ix.map_or(0, |ix| film.start(ix))
        });
        (start + self.at).min(film.length().saturating_sub(1))
    }

    /// Where it is now.
    fn position(&self) -> u32 {
        match &self.playing {
            Some(Playing {
                from,
                began: Some(began),
                ..
            }) => from.saturating_add(began.elapsed().as_millis() as u32),
            Some(Playing { from, .. }) => *from,
            None => self.at,
        }
    }

    fn pause(&mut self) {
        self.at = self.position();
        self.playing = None;
    }

    fn play_pause(&mut self, cx: &mut Context<Self>) {
        let length = self.length(cx);
        if length == 0 {
            return;
        }
        if self.playing.is_some() {
            self.pause();
        } else {
            self.board = false;
            let ended = self.at + FRAME >= length;
            self.drop_element();
            self.playing = Some(Playing {
                from: if ended { 0 } else { self.at },
                lap: 0,
                began: None,
            });
        }
        cx.notify();
    }

    fn seek(&mut self, at: u32, cx: &mut Context<Self>) {
        self.playing = None;
        self.drop_element();
        self.at = at.min(self.length(cx).saturating_sub(1));
        cx.notify();
    }

    fn step(&mut self, by: i64, cx: &mut Context<Self>) {
        self.pause();
        let at = i64::from(self.at) + by * i64::from(FRAME);
        self.seek(at.clamp(0, i64::from(u32::MAX)) as u32, cx);
    }

    fn toggle_board(&mut self, cx: &mut Context<Self>) {
        self.pause();
        self.leave_comparison(cx);
        self.drop_element();
        self.board = !self.board;
        self.drop_unseen();
        cx.notify();
    }

    /// Open on the storyboard a film that has files and no shots yet.
    fn settle_files(&mut self, cx: &App) {
        let film = self.source.read(cx);
        if film.revisions_loaded && !std::mem::replace(&mut self.read, true) {
            self.board |= film.shots.is_empty() && !film.files.is_empty();
        }
    }

    /// Copy the files dropped into the film, and show them.
    fn take_files(&mut self, paths: &ExternalPaths, window: &mut Window, cx: &mut Context<Self>) {
        if !self.board {
            self.toggle_board(cx);
        }
        let (entry, paths) = (self.entry.clone(), paths.paths().to_vec());
        self.defer_window(window, cx, move |root, window, cx| {
            root.workspace
                .update(cx, |workspace, cx| {
                    workspace.add_film_files(&entry, paths, cx)
                })
                .answered_in(root, window, cx, |root, taken, window, cx| {
                    if let Err(error) = taken {
                        root.show_error("Not added to the film".into(), error, window, cx);
                    }
                })
                .detach();
        });
    }

    fn toggle_tracks(&mut self, cx: &mut Context<Self>) {
        self.open = !self.open;
        self.drop_unseen();
        cx.notify();
    }

    /// Let go of what nothing on screen shows as selected.
    fn drop_unseen(&mut self) {
        let shown = match &self.selected {
            Some(Selected::Shot(_)) => self.open || self.board,
            Some(Selected::Caption(_) | Selected::Sound(_)) => self.open,
            Some(Selected::File(_)) => self.board,
            Some(Selected::Element(_)) | None => true,
        };
        if !shown {
            self.selected = None;
        }
    }

    /// Let go of what is selected in the picture, which is of its frame alone.
    fn drop_element(&mut self) {
        if matches!(self.selected, Some(Selected::Element(_))) {
            self.selected = None;
        }
    }

    fn shot_selected(&self, id: &str) -> bool {
        matches!(&self.selected, Some(Selected::Shot(shot)) if shot == id)
    }

    /// Take back one step: what is selected in the picture, the comparison,
    /// or what is selected in the tracks.
    fn dismiss(&mut self, cx: &mut Context<Self>) {
        match self.selected.take() {
            Some(Selected::Element(_)) => self.stage.unmark(cx),
            Some(_) => {}
            None if self.comparing.is_some() => self.leave_comparison(cx),
            None => cx.propagate(),
        }
        cx.notify();
    }

    /// What is selected, as an agent is told it.
    pub(crate) fn selection(&self, cx: &App) -> Option<String> {
        let film = self.source.read(cx);
        let seconds = |ms: u32| f64::from(ms / 10) / 100.;
        let named = |ix: usize| {
            let shot = &film.shots[ix];
            format!(
                "shot {} \u{201c}{}\u{201d} (id {})",
                ix + 1,
                shot.title,
                shot.id
            )
        };
        let ix_of = |id: &String| film.shots.iter().position(|shot| shot.id == *id);
        if let Some(ix) = self.comparing.as_ref().and_then(ix_of) {
            let at = seconds(self.at);
            return Some(format!(
                "{}, its new take beside the old one, {at} seconds in",
                named(ix)
            ));
        }
        match self.selected.as_ref()? {
            Selected::Element(Element { selector, text }) => {
                let ix = film.shot_at(self.at)?;
                let (at, within) = (seconds(self.at), seconds(self.at - film.start(ix)));
                let says = match text.is_empty() {
                    true => String::new(),
                    false => format!(", which says \u{201c}{text}\u{201d}"),
                };
                Some(format!(
                    "in {}, the element `{selector}`{says}, {within} seconds into the shot and {at} into the film",
                    named(ix)
                ))
            }
            Selected::Shot(id) => {
                let ix = ix_of(id)?;
                let within = self
                    .at
                    .checked_sub(film.start(ix))
                    .filter(|within| *within < film.shots[ix].length)
                    .map(|within| format!(", {} seconds into it", seconds(within)))
                    .unwrap_or_default();
                Some(format!("{}{within}", named(ix)))
            }
            Selected::Caption(id) => {
                let caption = film.captions.iter().find(|caption| caption.id == *id)?;
                Some(format!(
                    "in {}, the caption \u{201c}{}\u{201d}, from {} to {} seconds into the shot",
                    named(ix_of(&caption.shot)?),
                    caption.words,
                    seconds(caption.start),
                    seconds(caption.end)
                ))
            }
            Selected::Sound(id) => {
                let sound = film.sound(id)?;
                let of = match &sound.shot {
                    Some(shot) => format!("in {}, ", named(ix_of(shot)?)),
                    None => String::new(),
                };
                Some(format!(
                    "{of}the {} `{}` (sound id {id})",
                    sound.kind.key(),
                    sound.file
                ))
            }
            Selected::File(name) => {
                let file = film.file(name)?;
                Some(format!(
                    "the {} `{}` among the film\u{2019}s files",
                    file.kind.key(),
                    file.path().display()
                ))
            }
        }
    }

    /// Select shot `ix` in the storyboard, or with `open` show it in the film.
    fn pick(&mut self, ix: usize, open: bool, cx: &mut Context<Self>) {
        let film = self.source.read(cx);
        let Some(shot) = film.shots.get(ix) else {
            return;
        };
        let start = film.start(ix);
        let (id, offered) = (shot.id.clone(), shot.offered().is_some());
        self.board = !open;
        if open && offered {
            self.compare(id, cx);
            return;
        }
        self.selected = Some(Selected::Shot(id));
        self.drop_unseen();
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

    /// The top left: every shot in the storyboard, or the film.
    fn view_switch(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let view = cx.entity();
        div()
            .absolute()
            .top(px(GUTTER))
            .left(px(GUTTER))
            .occlude()
            .child(surface::of(
                "film-view-switch",
                SurfaceStyle::Glass(Glass::Regular),
                move |theme, _, cx| {
                    view.update(cx, |this, cx| {
                        let switch = |id, icon, said: &'static str, board: bool| {
                            let on = this.board == board;
                            theme
                                .toggle_group_icon(icon, on)
                                .id(id)
                                .with_tooltip(move |window, cx| Tooltip::text(said, window, cx))
                                .when(!on, |button| {
                                    button.on_click(
                                        cx.listener(|this, _, _, cx| this.toggle_board(cx)),
                                    )
                                })
                        };
                        canvas::tool_row()
                            .child(switch(
                                "film-view-storyboard",
                                icons::glyph::LayoutGrid,
                                "Storyboard",
                                true,
                            ))
                            .child(switch(
                                "film-view-film",
                                icons::multimedia::Film,
                                "Film",
                                false,
                            ))
                    })
                },
            ))
    }

    /// The top right: the film's size, which opens the sizes.
    fn corner(
        &mut self,
        size: Viewport,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let view = cx.entity();
        div()
            .absolute()
            .top(px(GUTTER))
            .right(px(GUTTER))
            .occlude()
            .child(surface::of(
                "film-size-glass",
                SurfaceStyle::Glass(Glass::Regular),
                move |theme, _, cx| {
                    view.update(cx, |this, cx| {
                        let button = web::viewport_button("film-size", theme, size, "Film size")
                            .on_click(cx.listener(move |this, _, window, cx| {
                                this.toggle_size_menu(size, window, cx)
                            }));
                        this.menu_trigger(button, Menu::Size, cx)
                    })
                },
            ))
            .children(self.menu_here(&Menu::Size, "film-size-menu", window, cx))
    }

    fn toggle_size_menu(&mut self, size: Viewport, window: &mut Window, cx: &mut Context<Self>) {
        self.toggle_menu(
            Menu::Size,
            Place::BelowEnd,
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
        );
    }

    /// The player, floating at the bottom middle.
    fn dock(&self, film: Film, cx: &mut Context<Self>) -> impl IntoElement {
        let view = cx.entity();
        div()
            .absolute()
            .left(px(DOCK_INSET))
            .right(px(DOCK_INSET))
            .bottom(px(DOCK_INSET))
            .flex()
            .justify_center()
            .child(
                div()
                    .w_full()
                    .max_w(px(DOCK_WIDTH))
                    .occlude()
                    .child(surface::of(
                        "film-player",
                        SurfaceStyle::Glass(Glass::Regular),
                        move |theme, _, cx| {
                            view.update(cx, |this, cx| this.player(&film, theme, cx))
                        },
                    )),
            )
    }

    fn player(&self, film: &Film, theme: &Theme, cx: &mut Context<Self>) -> Div {
        let row = canvas::tool_row()
            .w_full()
            .h(px(canvas::TOOL_ROW_HEIGHT))
            .rounded(px(canvas::TOOL_ROW_HEIGHT / 2.));
        if let Some(exporting) = Exports::of(&self.entry, cx) {
            return row.children(exporting.bar(&self.entry, theme));
        }
        row.child(
            theme
                .icon_button(
                    match self.playing {
                        Some(_) => icons::multimedia::Pause,
                        None => icons::multimedia::Play,
                    },
                    ButtonStyle::Ghost,
                    None,
                )
                .rounded_full()
                .id("film-play")
                .with_tooltip(|window, cx| {
                    Tooltip::with_keystroke("Play or pause", "space", window, cx)
                })
                .on_click(cx.listener(|this, _, _, cx| this.play_pause(cx))),
        )
        .child(
            div()
                .flex_none()
                .pl(px(4.))
                .w(px(CLOCK_WIDTH))
                .text_style(TextStyle::Callout)
                .text_color(theme.text_muted)
                .flex()
                .gap(px(4.))
                .child(div().text_color(theme.text).child(clock(self.at)))
                .child(format!("/ {}", clock(film.length()))),
        )
        .child(self.line(film, cx))
        .when(self.comparing.is_none(), |row| {
            let (icon, said) = match self.open {
                true => (icons::arrows::ChevronDown, "Hide tracks"),
                false => (icons::arrows::ChevronUp, "Show tracks"),
            };
            row.child(canvas::tool_divider(theme)).child(
                theme
                    .icon_button(icon, ButtonStyle::Ghost, None)
                    .rounded_full()
                    .id("film-tracks")
                    .with_tooltip(move |window, cx| Tooltip::text(said, window, cx))
                    .on_click(cx.listener(|this, _, _, cx| this.toggle_tracks(cx))),
            )
        })
    }

    /// Where the film is, on a line of its length, with the shots that did not
    /// draw, and those with a new take to choose, marked on it.
    fn line(&self, film: &Film, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = Theme::of(cx).clone();
        let length = film.length().max(1);
        let share = move |ms: u32| ms as f32 / length as f32;
        let marked: Vec<_> = (0..film.shots.len())
            .filter_map(|ix| {
                let tint = match self.stage.trouble(film, ix) {
                    Some(_) => theme.danger,
                    None => film.shots[ix].offered().map(|_| theme.accent)?,
                };
                Some(
                    div()
                        .absolute()
                        .top(px(6.))
                        .h(px(4.))
                        .rounded_full()
                        .left(relative(share(film.start(ix))))
                        .w(relative(share(film.shots[ix].length)))
                        .bg(tint),
                )
            })
            .collect();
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
            .children(marked)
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
    type Key = Menu;

    fn menu(&self) -> &ContextMenu<Self, Menu> {
        &self.menu
    }

    fn menu_mut(&mut self) -> &mut ContextMenu<Self, Menu> {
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
        let shown = self.shown(cx);
        let length = shown.first().map_or(0, Film::length);
        let mut position = self.position();
        if position >= length {
            // A comparison goes round until it is paused.
            self.playing = self
                .playing
                .take()
                .filter(|_| self.comparing.is_some())
                .map(|playing| Playing {
                    from: 0,
                    lap: playing.lap + 1,
                    began: None,
                });
            if self.playing.is_some() {
                position = 0;
            }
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
        if empty {
            self.stage = Stage::default();
        }
        let body = if empty && (!self.board || film.files.is_empty()) {
            theme
                .empty_state(
                    icons::multimedia::Clapperboard,
                    "No shots yet",
                    "Drop files here, or ask an agent for a film",
                )
                .size_full()
                .into_any_element()
        } else if self.board {
            self.storyboard(&film, window, cx)
        } else {
            if film.revisions_loaded {
                self.draw(&shown, window, cx);
            }
            match self.comparing.is_some() {
                true => self.comparison(&shown, cx),
                false => self.picture(&shown[0], cx),
            }
        };
        let boxed = !empty && !self.board;
        div()
            .relative()
            .size_full()
            .min_h_0()
            .flex()
            .flex_col()
            .track_focus(&self.focus)
            .key_context(CONTEXT)
            .on_action(cx.listener(|this, _: &PlayPause, _, cx| this.play_pause(cx)))
            .on_action(cx.listener(|this, _: &PreviousFrame, _, cx| this.step(-1, cx)))
            .on_action(cx.listener(|this, _: &NextFrame, _, cx| this.step(1, cx)))
            .on_action(cx.listener(|this, _: &Dismiss, _, cx| this.dismiss(cx)))
            .on_action(cx.listener(|this, _: &Remove, window, cx| this.remove(window, cx)))
            .child(
                div()
                    .relative()
                    .flex_1()
                    .min_h_0()
                    .when(boxed, |view| view.px(px(GUTTER)).pt(px(HEAD)).pb(px(FOOT)))
                    .child(
                        div()
                            .relative()
                            .size_full()
                            .overflow_hidden()
                            .child(measure)
                            .child(body)
                            .children(self.stills.host()),
                    )
                    .child(self.view_switch(cx))
                    .child(self.corner(film.size, window, cx))
                    .when(!empty, |view| view.child(self.dock(shown[0].clone(), cx))),
            )
            .when(self.open && !empty && self.comparing.is_none(), |view| {
                let tracks = self.tracks(&shown[0], window, cx);
                view.child(
                    layout::sheet(div(), &theme)
                        .relative()
                        .rounded_t(px(Theme::control_radius()))
                        .flex_none()
                        .max_h(relative(SHEET))
                        .flex()
                        .flex_col()
                        .child(tracks),
                )
            })
            .children(self.menu_here(&Menu::Clip, "film-clip-menu", window, cx))
            // Over the controls too, which keep the pointer from what is under
            // them.
            .child(detail::drop_wash(&theme).on_drop(cx.listener(
                |this, paths: &ExternalPaths, window, cx| this.take_files(paths, window, cx),
            )))
    }
}

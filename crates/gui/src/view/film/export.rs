//! A film written out: an MP4 of the whole of it, or one frame as a PNG.

use crate::{
    model::{media::Png as _, workspace::Entry},
    view::{
        film::{
            FilmView,
            reel::{Folder, Reel},
        },
        kit::{
            menu::{self, Act},
            text,
        },
        window::root::Cydonia,
    },
};
use artifact::film::Film;
use bezel::{
    gpui::{
        AnyElement, App, AsyncWindowContext, Context, Global, Task, WeakEntity, Window, div,
        prelude::*, px,
    },
    theme::{TextStyle, Theme, Typeset as _},
    ui::{
        icons,
        menu::Item,
        tooltip::{Tooltip, TooltipExt as _},
        widgets::{ButtonStyle, Buttons as _, Controls as _},
    },
};
use std::{collections::HashMap, path::PathBuf};

/// Wide enough for `Exporting 100%`, so that the bar beside it holds still.
const LABEL_WIDTH: f32 = 104.;
/// The frames the film's sound is mixed for at a time: ten seconds of them.
#[cfg(any(target_os = "macos", windows))]
const MIXED: u32 = 300;

/// What a film is written as.
#[derive(Clone, Copy, PartialEq)]
enum Output {
    /// The whole film.
    #[cfg(any(target_os = "macos", windows))]
    Movie,
    /// The whole film, without its captions.
    #[cfg(any(target_os = "macos", windows))]
    Uncaptioned,
    /// The frame it is on.
    Frame,
}

impl Output {
    const OFFERED: &'static [Self] = &[
        #[cfg(any(target_os = "macos", windows))]
        Self::Movie,
        #[cfg(any(target_os = "macos", windows))]
        Self::Uncaptioned,
        Self::Frame,
    ];

    fn label(self) -> &'static str {
        match self {
            #[cfg(any(target_os = "macos", windows))]
            Self::Movie => "MP4…",
            #[cfg(any(target_os = "macos", windows))]
            Self::Uncaptioned => "MP4 without captions…",
            Self::Frame => "This frame as PNG…",
        }
    }

    /// Whether it is there to write of `film`.
    fn fits(self, film: &Film) -> bool {
        match self {
            #[cfg(any(target_os = "macos", windows))]
            Self::Uncaptioned => !film.captions.is_empty(),
            _ => !film.shots.is_empty(),
        }
    }

    /// What it writes of `film`.
    fn of(self, film: &Film) -> Film {
        match self {
            #[cfg(any(target_os = "macos", windows))]
            Self::Uncaptioned => Film {
                captions: Vec::new(),
                ..film.clone()
            },
            _ => film.clone(),
        }
    }

    fn extension(self) -> &'static str {
        match self {
            #[cfg(any(target_os = "macos", windows))]
            Self::Movie | Self::Uncaptioned => "mp4",
            Self::Frame => "png",
        }
    }
}

/// An export under way. Dropped, it stops and leaves no file.
pub(super) struct Exporting {
    /// How much of it is written, from 0 to 1.
    done: f32,
    _task: Task<()>,
}

/// The exports under way, by their films. One goes on whichever tabs and
/// spaces are open.
#[derive(Default)]
pub(super) struct Exports(HashMap<Entry, Exporting>);

impl Global for Exports {}

impl Exports {
    pub(super) fn of<'a>(film: &Entry, cx: &'a App) -> Option<&'a Exporting> {
        cx.try_global::<Self>()?.0.get(film)
    }

    /// Write `film` as `output` to `to`. A failure is said in the window's
    /// error dialog.
    #[allow(clippy::too_many_arguments)]
    fn start(
        entry: Entry,
        folder: Folder,
        film: Film,
        output: Output,
        at: u32,
        to: PathBuf,
        root: WeakEntity<Cydonia>,
        window: &mut Window,
        cx: &mut App,
    ) {
        let exported = entry.clone();
        let task = window.spawn(cx, async move |cx| {
            let result = write(&exported, folder, &film, output, at, to, cx).await;
            let _ = cx.update(|window, cx| {
                cx.default_global::<Self>().0.remove(&exported);
                if let Err(error) = result {
                    let _ = root.update(cx, |root, cx| {
                        root.show_error("Cannot export film".into(), error, window, cx)
                    });
                }
            });
        });
        let exporting = Exporting {
            done: 0.,
            _task: task,
        };
        cx.default_global::<Self>().0.insert(entry, exporting);
    }
}

impl Exporting {
    /// What the player of `film` holds while it is written.
    pub(super) fn bar(&self, film: &Entry, theme: &Theme) -> [AnyElement; 3] {
        let film = film.clone();
        [
            div()
                .flex_none()
                .pl(px(6.))
                .w(px(LABEL_WIDTH))
                .text_style(TextStyle::Callout)
                .text_color(theme.text_muted)
                .child(format!("Exporting {}%", (self.done * 100.) as u32))
                .into_any_element(),
            div()
                .flex_1()
                .mx(px(10.))
                .child(theme.progress_bar(self.done))
                .into_any_element(),
            theme
                .icon_button(icons::glyph::X, ButtonStyle::Ghost, None)
                .rounded_full()
                .id("film-export-cancel")
                .with_tooltip(|window, cx| Tooltip::text("Cancel export", window, cx))
                .on_click(move |_, _, cx| {
                    cx.default_global::<Exports>().0.remove(&film);
                })
                .into_any_element(),
        ]
    }
}

impl FilmView {
    /// The Export submenu of the film's menu; `None` with no shots to write.
    pub(crate) fn export_menu(&self, cx: &App) -> Option<(Item, Act<Cydonia>)> {
        let film = self.source.read(cx);
        if film.shots.is_empty() {
            return None;
        }
        let exporting = Exports::of(&self.entry, cx).is_some();
        let rows = Output::OFFERED
            .iter()
            .filter(|output| output.fits(film))
            .map(|&output| {
                let entry = self.entry.clone();
                menu::row::<Cydonia>(
                    Item::action(output.label()).disabled(exporting),
                    move |root, window, cx| {
                        if let Some(view) = root.film_view_of(&entry, cx) {
                            view.update(cx, |view, cx| view.export(output, window, cx));
                        }
                    },
                )
            })
            .collect();
        Some(menu::submenu("Export", icons::arrows::Download, rows))
    }

    /// Write the film as `output` where the person picks.
    fn export(&mut self, output: Output, window: &mut Window, cx: &mut Context<Self>) {
        let workspace = self.workspace.read(cx);
        let Some((project, folder)) = workspace
            .project(self.entry.project)
            .zip(Folder::of(&self.entry, workspace))
        else {
            return;
        };
        let directory = project.path.clone();
        self.pause();
        let film = output.of(self.source.read(cx));
        let at = self.film_time(cx);
        let name = format!("{}.{}", text::file_name(film.label()), output.extension());
        let picked = cx.prompt_for_new_path(&directory, Some(&name));
        let (entry, root) = (self.entry.clone(), self.root.clone());
        window
            .spawn(cx, async move |cx| {
                if let Ok(Ok(Some(to))) = picked.await {
                    let _ = cx.update(|window, cx| {
                        Exports::start(entry, folder, film, output, at, to, root, window, cx)
                    });
                }
            })
            .detach();
    }
}

async fn write(
    #[cfg_attr(not(any(target_os = "macos", windows)), allow(unused_variables))] entry: &Entry,
    folder: Folder,
    film: &Film,
    output: Output,
    at: u32,
    to: PathBuf,
    cx: &mut AsyncWindowContext,
) -> Result<(), String> {
    let reel = cx
        .update(|window, cx| Reel::open(folder, film.size, true, window, cx))
        .map_err(|error| error.to_string())??;
    match output {
        Output::Frame => {
            let picture = reel.frame(film, at, cx).await?;
            cx.background_executor()
                .spawn(async move { anyhow::Ok(artifact::fs::save(&to, picture.png()?)?) })
                .await
                .map_err(|error| error.to_string())
        }
        #[cfg(any(target_os = "macos", windows))]
        Output::Movie | Output::Uncaptioned => {
            use crate::model::movie::{Movie, RATE, SAMPLES};

            let of = (u64::from(film.length()) * u64::from(RATE)).div_ceil(1000) as u32;
            let sounding = film.soundtrack().next().is_some();
            let each = SAMPLES / RATE;
            let sound = sounding.then_some(of * each);
            let mut movie = Movie::start(to, (film.size.width, film.size.height), sound);
            // Frames whose sound the movie has.
            let mut heard = 0;
            for frame in 0..of {
                while sounding && heard < of.min(frame + MIXED) {
                    let next = MIXED.min(of - heard);
                    let from = heard / RATE * 1000;
                    movie
                        .sound(reel.mix(film, from, next * each, cx).await?)
                        .await?;
                    heard += next;
                }
                let at = (u64::from(frame) * 1000 / u64::from(RATE)) as u32;
                movie.picture(reel.frame(film, at, cx).await?).await?;
                cx.update(|_, cx| {
                    if let Some(exporting) = cx.default_global::<Exports>().0.get_mut(entry) {
                        exporting.done = frame as f32 / of as f32;
                    }
                })
                .map_err(|error| error.to_string())?;
            }
            movie.finish().await
        }
    }
}

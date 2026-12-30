//! A film written out: an MP4 of the whole of it, or one frame as a PNG.

use crate::{
    model::media::Png as _,
    view::{
        film::{FilmView, reel::Reel},
        kit::{
            menu::{self, Act},
            text,
        },
        window::{reach::InWindow as _, root::Cydonia},
    },
};
use artifact::film::Film;
use bezel::{
    gpui::{
        AnyElement, App, AsyncWindowContext, Context, Task, WeakEntity, Window, div, prelude::*, px,
    },
    theme::{TextStyle, Theme, Typeset as _},
    ui::{
        icons,
        menu::Item,
        tooltip::{Tooltip, TooltipExt as _},
        widgets::{ButtonStyle, Buttons as _, Controls as _},
    },
};
use std::path::PathBuf;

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

impl Exporting {
    /// What the film's player holds while it is written.
    pub(super) fn bar(&self, theme: &Theme, cx: &mut Context<FilmView>) -> [AnyElement; 3] {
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
                .id("film-export-cancel")
                .with_tooltip(|window, cx| Tooltip::text("Cancel export", window, cx))
                .on_click(cx.listener(|this, _, _, cx| {
                    this.exporting = None;
                    cx.notify();
                }))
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
        let rows = Output::OFFERED
            .iter()
            .filter(|output| output.fits(film))
            .map(|&output| {
                let entry = self.entry.clone();
                menu::row::<Cydonia>(
                    Item::action(output.label()).disabled(self.exporting.is_some()),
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

    /// Write the film as `output` where the person picks. A failure is said
    /// in the window's error dialog.
    fn export(&mut self, output: Output, window: &mut Window, cx: &mut Context<Self>) {
        let workspace = self.workspace.read(cx);
        let Some(project) = workspace.project(self.entry.project) else {
            return;
        };
        self.pause();
        let film = output.of(self.source.read(cx));
        let at = self.film_time(cx);
        let name = format!("{}.{}", text::file_name(film.label()), output.extension());
        let picked = cx.prompt_for_new_path(&project.path, Some(&name));
        cx.spawn_in(window, async move |this, cx| {
            if let Ok(Ok(Some(to))) = picked.await {
                let _ = this.update_in(cx, |this, window, cx| {
                    this.write(film, output, at, to, window, cx)
                });
            }
        })
        .detach();
    }

    fn write(
        &mut self,
        film: Film,
        output: Output,
        at: u32,
        to: PathBuf,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let task = cx.spawn_in(window, async move |this, cx| {
            let result = write(&this, &film, output, at, to, cx).await;
            let _ = this.update_in(cx, |this, window, cx| {
                this.exporting = None;
                cx.notify();
                if let Err(error) = result {
                    this.defer_window(window, cx, move |root, window, cx| {
                        root.show_error("Cannot export film".into(), error, window, cx)
                    });
                }
            });
        });
        self.exporting = Some(Exporting {
            done: 0.,
            _task: task,
        });
        cx.notify();
    }
}

async fn write(
    this: &WeakEntity<FilmView>,
    film: &Film,
    output: Output,
    at: u32,
    to: PathBuf,
    cx: &mut AsyncWindowContext,
) -> Result<(), String> {
    // On a page the window holds, so that it goes on with the film's tab
    // behind another.
    let reel = this
        .update_in(cx, |this, window, cx| {
            let folder = this.folder(cx).ok_or("The film's project is closed")?;
            let reel = Reel::open(folder, film.size, true, window, cx)?;
            let page = reel.browser.clone();
            this.defer_window(window, cx, move |root, _, cx| root.host_page(&page, cx));
            Ok::<_, String>(reel)
        })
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
                this.update(cx, |this, cx| {
                    if let Some(exporting) = &mut this.exporting {
                        exporting.done = frame as f32 / of as f32;
                        cx.notify();
                    }
                })
                .map_err(|error| error.to_string())?;
            }
            movie.finish().await
        }
    }
}

//! A film's frames as an agent asks for them: the window's `frames` service.

use crate::{
    model::{host::Host, media::Png as _, project::Machine, workspace::Entry},
    view::{
        film::{
            clock,
            reel::{Folder, Reel},
        },
        window::root::Cydonia,
    },
};
use artifact::{film::Film, kind::Kind, web::Viewport};
use base64::{Engine as _, prelude::BASE64_STANDARD};
use bezel::gpui::{AnyWindowHandle, AsyncApp, Context, RenderImage, WeakEntity, Window};
use futures::StreamExt as _;
use image::{Rgba, RgbaImage, imageops};
use protocol::{
    frames,
    window::{Image, MAX_FRAMES, Page},
};
use std::{fmt::Write as _, path::Path};

/// The longest side of a frame on its own, and of one in a sheet, in pixels.
const LONE: u32 = 1280;
const IN_SHEET: u32 = 480;
const COLUMNS: usize = 3;
/// Between the frames of a sheet, in pixels.
const GAP: u32 = 8;
const GROUND: Rgba<u8> = Rgba([128, 128, 128, 255]);

impl Cydonia {
    /// Answer the window's `frames` service, one call at a time. Called once,
    /// with the window.
    pub(crate) fn take_frames(&self, window: &Window, cx: &mut Context<Self>) {
        let window = window.window_handle();
        let mut asks = Host::serve::<frames::Service>(cx);
        cx.spawn(async move |this, cx| {
            while let Some((machine, request, reply)) = asks.next().await {
                let answer = match request {
                    frames::Request::draw {
                        project,
                        film,
                        trying,
                        at,
                    } => {
                        let drawn = draw(&this, window, machine, &project, film, trying, at, cx);
                        frames::Response::draw(drawn.await)
                    }
                    frames::Request::Snapshot => frames::Response::Snapshot(()),
                };
                let _ = reply.send(Ok(answer));
                if this.upgrade().is_none() {
                    return;
                }
            }
        })
        .detach();
    }

    /// Film `id` of `machine`'s project at `project`, with shot `trying`'s
    /// next take playing where one is named, and a page of its own to draw it
    /// on, hosted by the window.
    fn frames_page(
        &mut self,
        machine: Machine,
        project: &Path,
        id: String,
        trying: Option<&str>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<(Film, Reel), String> {
        let project = self
            .workspace
            .update(cx, |workspace, _| workspace.intern(machine, project));
        let entry = Entry {
            project,
            kind: Kind::Film,
            id,
        };
        let workspace = self.workspace.read(cx);
        let film = workspace
            .film_entity(&entry)
            .ok_or("the film is no longer available")?
            .read(cx);
        let film = match trying {
            Some(shot) => film.trying(shot).ok_or("the shot has no new take")?,
            None => film.clone(),
        };
        let folder = Folder::of(&entry, workspace).ok_or("the film's project is closed")?;
        let reel = Reel::open(folder, film.size, true, window, cx)?;
        self.host_page(&reel.browser, cx);
        Ok((film, reel))
    }
}

#[allow(clippy::too_many_arguments)]
async fn draw(
    this: &WeakEntity<Cydonia>,
    window: AnyWindowHandle,
    machine: Machine,
    project: &Path,
    film: String,
    trying: Option<String>,
    at: Vec<u32>,
    cx: &mut AsyncApp,
) -> Result<Page, String> {
    if at.is_empty() || at.len() > MAX_FRAMES {
        return Err(format!("ask for 1 to {MAX_FRAMES} frames"));
    }
    let (film, reel) = window
        .update(cx, |_, window, cx| {
            this.update(cx, |this, cx| {
                this.frames_page(machine, project, film, trying.as_deref(), window, cx)
            })
        })
        .map_err(|error| error.to_string())?
        .map_err(|error| error.to_string())??;
    pictures(&film, &reel, &at, cx).await
}

/// The film's picture at each of `at`: one, or a sheet of them. A frame that
/// did not draw is left out of the picture, and why said.
async fn pictures(film: &Film, reel: &Reel, at: &[u32], cx: &mut AsyncApp) -> Result<Page, String> {
    let longest = match at.len() {
        1 => LONE,
        _ => IN_SHEET,
    };
    let size = scaled(film.size, longest);
    let mut said = String::new();
    let mut frames = Vec::with_capacity(at.len());
    for (ix, &ms) in at.iter().enumerate() {
        let shot = film.shot_at(ms).ok_or("the film has no shots")?;
        let name = format!(
            "{}. {}, shot {} {}",
            ix + 1,
            clock(ms),
            shot + 1,
            film.shots[shot].title
        );
        match reel.picture(film, shot, ms, size.0, cx).await {
            Ok(picture) => {
                let _ = writeln!(said, "{name}");
                frames.push(Some(raster(&picture)?));
            }
            Err(error) => {
                let _ = writeln!(said, "{name}: did not draw. {error}");
                frames.push(None);
            }
        }
    }
    let mut page = Page::said(said.trim_end());
    if frames.iter().any(Option::is_some) {
        let png = cx
            .background_executor()
            .spawn(async move {
                let sheet = RenderImage::new(vec![image::Frame::new(sheet(frames, size))]);
                sheet.png().map_err(|error| error.to_string())
            })
            .await?;
        page.images.push(Image {
            data: BASE64_STANDARD.encode(png),
            mime_type: "image/png".to_owned(),
        });
    }
    Ok(page)
}

/// `size` with its longer side `longest`.
fn scaled(size: Viewport, longest: u32) -> (u32, u32) {
    let side = size.width.max(size.height);
    (size.width * longest / side, size.height * longest / side)
}

/// `picture`'s pixels, in the order of its own channels.
fn raster(picture: &RenderImage) -> Result<RgbaImage, String> {
    let size = picture.size(0);
    let pixels = picture.as_bytes(0).unwrap_or_default().to_vec();
    RgbaImage::from_raw(size.width.0 as u32, size.height.0 as u32, pixels)
        .ok_or_else(|| "the frame has invalid dimensions".to_owned())
}

/// `frames` laid out left to right and top to bottom, each `size`.
fn sheet(mut frames: Vec<Option<RgbaImage>>, (width, height): (u32, u32)) -> RgbaImage {
    if frames.len() == 1
        && let Some(frame) = frames.pop().flatten()
    {
        return frame;
    }
    let columns = frames.len().min(COLUMNS) as u32;
    let rows = frames.len().div_ceil(COLUMNS) as u32;
    let mut sheet = RgbaImage::from_pixel(
        columns * (width + GAP) - GAP,
        rows * (height + GAP) - GAP,
        GROUND,
    );
    for (ix, frame) in frames.into_iter().enumerate() {
        let (column, row) = ((ix % COLUMNS) as u32, (ix / COLUMNS) as u32);
        if let Some(frame) = frame {
            imageops::replace(
                &mut sheet,
                &frame,
                i64::from(column * (width + GAP)),
                i64::from(row * (height + GAP)),
            );
        }
    }
    sheet
}

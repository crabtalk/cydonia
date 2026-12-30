//! An MP4 written a picture at a time, with the system's H.264 encoder, and
//! its sound with the AAC one. macOS and Windows only.

use bezel::gpui::RenderImage;
use futures::{
    SinkExt as _, StreamExt as _,
    channel::{mpsc, oneshot},
    executor,
};
use std::{
    path::{Path, PathBuf},
    sync::{
        Arc,
        atomic::{AtomicU64, Ordering},
    },
    thread,
};

#[cfg(target_os = "macos")]
mod macos;
#[cfg(windows)]
mod windows;
#[cfg(target_os = "macos")]
type Current = macos::Writer;
#[cfg(windows)]
type Current = windows::Writer;

/// Pictures a second.
pub const RATE: u32 = 30;
/// Samples of sound a second, on each side.
pub const SAMPLES: u32 = 48_000;
const SIDES: u32 = 2;
/// Bits a second spent on the sound.
const SOUND_BITS: u32 = 192_000;
/// Bits spent on a pixel of a picture: enough that small text stays sharp.
const BITS: f64 = 0.2;
/// Pictures waiting for the encoder. Each is several megabytes.
const WAITING: usize = 2;

/// Tells apart movies written to one place, a cancelled one still stopping
/// among them.
static NEXT: AtomicU64 = AtomicU64::new(1);

/// An MP4 being written. Dropped before [`Self::finish`], it leaves nothing.
pub struct Movie {
    parts: mpsc::Sender<Part>,
    written: oneshot::Receiver<Result<(), String>>,
}

enum Part {
    Picture(Arc<RenderImage>),
    Sound(Vec<i16>),
    End,
}

impl Movie {
    /// Start one at `to`, `width` by `height`, both even, with
    /// `sound` samples of sound on each side, or none. What is at `to` stays
    /// until the movie is finished.
    pub fn start(to: PathBuf, (width, height): (u32, u32), sound: Option<u32>) -> Self {
        let (parts, waiting) = mpsc::channel(WAITING);
        let (done, written) = oneshot::channel();
        thread::spawn(move || {
            let _ = done.send(write(&to, width, height, sound, waiting));
        });
        Self { parts, written }
    }

    /// Add `picture`, which is as wide and tall as the movie, after the last,
    /// once the encoder has room for it.
    pub async fn picture(&mut self, picture: Arc<RenderImage>) -> Result<(), String> {
        self.send(Part::Picture(picture)).await
    }

    /// Add `samples` at [`SAMPLES`], left before right, after the last. The
    /// encoder takes no picture until it has the sound of some seconds after
    /// it, or all there is.
    pub async fn sound(&mut self, samples: Vec<i16>) -> Result<(), String> {
        self.send(Part::Sound(samples)).await
    }

    async fn send(&mut self, part: Part) -> Result<(), String> {
        match self.parts.send(part).await {
            Ok(()) => Ok(()),
            Err(_) => Err(self.failure().await),
        }
    }

    pub async fn finish(mut self) -> Result<(), String> {
        self.send(Part::End).await?;
        (&mut self.written).await.unwrap_or_else(|_| Err(stopped()))
    }

    /// Why the encoder stopped taking pictures.
    async fn failure(&mut self) -> String {
        match (&mut self.written).await {
            Ok(Err(error)) => error,
            _ => stopped(),
        }
    }
}

fn stopped() -> String {
    "The movie writer stopped".to_owned()
}

/// Write `parts` beside `to`, and put them in its place once they are whole.
fn write(
    to: &Path,
    width: u32,
    height: u32,
    sound: Option<u32>,
    mut parts: mpsc::Receiver<Part>,
) -> Result<(), String> {
    let name = to.file_name().unwrap_or_default().to_string_lossy();
    let id = NEXT.fetch_add(1, Ordering::Relaxed);
    let draft = to.with_file_name(format!(".{name}.{}-{id}.part.mp4", std::process::id()));
    let _ = std::fs::remove_file(&draft);
    let written = Current::open(&draft, width, height, sound).and_then(|mut writer| {
        while let Some(part) = executor::block_on(parts.next()) {
            match part {
                Part::Picture(picture) => writer.picture(pixels(&picture, width, height)?)?,
                Part::Sound(samples) => writer.sound(&samples)?,
                Part::End => return writer.finish(),
            }
        }
        writer.cancel();
        Err("The export was cancelled".to_owned())
    });
    let placed =
        written.and_then(|()| std::fs::rename(&draft, to).map_err(|error| error.to_string()));
    if placed.is_err() {
        let _ = std::fs::remove_file(&draft);
    }
    placed
}

/// `picture`'s pixels, four bytes each, blue first, from the top row down.
fn pixels(picture: &RenderImage, width: u32, height: u32) -> Result<&[u8], String> {
    let size = picture.size(0);
    if (size.width.0 as u32, size.height.0 as u32) != (width, height) {
        return Err(format!(
            "A picture is {} × {}, and the film {width} × {height}",
            size.width.0, size.height.0
        ));
    }
    picture
        .as_bytes(0)
        .ok_or_else(|| "A picture has no pixels".to_owned())
}

/// The system's encoders, writing one file. Used on one thread.
trait Encoder: Sized {
    /// Start the file at `path`, with `sound` samples of sound on each side.
    fn open(path: &Path, width: u32, height: u32, sound: Option<u32>) -> Result<Self, String>;
    /// Add a picture of [`pixels`] after the last.
    fn picture(&mut self, pixels: &[u8]) -> Result<(), String>;
    /// Add samples, left before right, after the last.
    fn sound(&mut self, samples: &[i16]) -> Result<(), String>;
    /// Complete the file, which fails with less sound than it was opened for.
    fn finish(self) -> Result<(), String>;
    /// Stop, and leave a file for the caller to remove.
    fn cancel(self);
}

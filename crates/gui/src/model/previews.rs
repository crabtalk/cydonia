//! The pictures of rendered pages, kept as files in the cache directory: an
//! artboard's, a film's shot's or its file's, and the last one of an HTML file
//! on a canvas. One picture is
//! kept per page and viewport, at most [`WIDTH`] wide, and is not held in
//! memory here.
//!
//! A file is named `<slot>-<revision>-<height>.png`, with `-<length>` after the
//! height of a recording's, so what is kept is known from the directory's
//! listing alone.

use crate::{
    agent,
    model::{capped::Capped, media::Png as _},
};
use artifact::{fs, project, web::Viewport};
use bezel::gpui::{App, Global, RenderImage, Task};
use image::{Frame, RgbaImage, imageops};
use std::{
    collections::{HashMap, HashSet},
    path::{Path, PathBuf},
    sync::Arc,
    time::SystemTime,
};

/// Where the pictures are, under the cache directory.
const DIR: &str = "previews";
/// How many bytes the pictures are held to, all together.
const CAP: u64 = 256 << 20;
const EXTENSION: &str = "png";
/// The widest a picture is kept.
pub const WIDTH: u32 = 960;

/// A page at a viewport, which one picture is kept of.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct Slot(String);

impl Slot {
    /// The slot of the page read at `path`, which names its project and, for
    /// another machine's, the machine.
    pub fn new(path: &Path, viewport: Viewport) -> Self {
        let Viewport { width, height } = viewport;
        Self(project::version(
            format!("{}\n{width}x{height}", path.display()).as_bytes(),
        ))
    }
}

/// What is known of a picture without reading it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Saved {
    /// What the page was made of when it was rendered; empty where that is
    /// not known.
    pub revision: String,
    /// The page's whole height, in its own pixels.
    pub height: u32,
    /// How long it plays, in milliseconds, for a recording.
    pub length: Option<u32>,
}

pub struct Previews {
    dir: PathBuf,
    /// Whether the directory was listed.
    loaded: bool,
    saved: HashMap<Slot, Saved>,
    files: Capped<Slot>,
}

impl Global for Previews {}

impl Previews {
    /// Install the pictures, under the cache directory. Nothing is read
    /// before [`Self::load`].
    pub fn install(cx: &mut App) {
        let dir = agent::cache_dir()
            .unwrap_or_else(|| std::env::temp_dir().join("cydonia"))
            .join(DIR);
        cx.set_global(Self::new(dir, CAP));
    }

    /// The pictures under `dir`, held to `cap` bytes.
    pub fn new(dir: PathBuf, cap: u64) -> Self {
        Self {
            dir,
            loaded: false,
            saved: HashMap::new(),
            files: Capped::new(cap),
        }
    }

    /// List the pictures kept, once. [`Self::saved`] knows of none before.
    pub fn load(&mut self) {
        if std::mem::replace(&mut self.loaded, true) {
            return;
        }
        let Ok(entries) = std::fs::read_dir(&self.dir) else {
            return;
        };
        for entry in entries.flatten() {
            let (Some((slot, saved)), Ok(meta)) = (Saved::named(&entry.path()), entry.metadata())
            else {
                continue;
            };
            let used = meta.modified().unwrap_or(SystemTime::UNIX_EPOCH);
            self.files.insert(slot.clone(), meta.len(), used);
            self.saved.insert(slot, saved);
        }
    }

    pub fn saved(&self, slot: &Slot) -> Option<&Saved> {
        self.saved.get(slot)
    }

    /// Where the picture `saved` of `slot` is.
    pub fn path(&self, slot: &Slot, saved: &Saved) -> PathBuf {
        let length = saved
            .length
            .map(|length| format!("-{length}"))
            .unwrap_or_default();
        self.dir.join(format!(
            "{}-{}-{}{length}.{EXTENSION}",
            slot.0, saved.revision, saved.height
        ))
    }

    /// Hold the picture written at [`Self::path`] in place of the one kept of
    /// `slot`, then remove the least recently used ones not in `pinned` until
    /// the rest fit the cap.
    pub fn add(&mut self, slot: Slot, saved: Saved, size: u64, pinned: &HashSet<Slot>) {
        if self.saved.get(&slot) != Some(&saved) {
            self.remove(&slot);
        }
        self.files.insert(slot.clone(), size, SystemTime::now());
        self.saved.insert(slot, saved);
        for gone in self.files.trim(pinned) {
            self.remove(&gone);
        }
    }

    /// Remove the picture kept of `slot`.
    pub fn remove(&mut self, slot: &Slot) {
        self.files.remove(slot);
        if let Some(saved) = self.saved.remove(slot) {
            let _ = std::fs::remove_file(self.path(slot, &saved));
        }
    }

    /// Keep `image` as the picture of `slot`. Those in `pinned` are not
    /// removed to make room for it.
    pub fn save(
        cx: &mut App,
        slot: Slot,
        saved: Saved,
        image: Arc<RenderImage>,
        pinned: HashSet<Slot>,
    ) -> Task<Result<(), String>> {
        let path = cx.global::<Self>().path(&slot, &saved);
        let written = cx
            .background_executor()
            .spawn(async move { write(&path, &image) });
        cx.spawn(async move |cx| {
            let size = written.await?;
            cx.update(|cx| cx.global_mut::<Self>().add(slot, saved, size, &pinned));
            Ok(())
        })
    }

    /// The picture kept of `slot`, no wider than `width`. One that cannot be
    /// read is removed.
    pub fn read(cx: &mut App, slot: Slot, width: u32) -> Task<Option<Arc<RenderImage>>> {
        let previews = cx.global_mut::<Self>();
        let Some(saved) = previews.saved.get(&slot).cloned() else {
            return Task::ready(None);
        };
        previews.files.touch(&slot);
        let path = previews.path(&slot, &saved);
        let read = cx
            .background_executor()
            .spawn(async move { read(&path, width) });
        cx.spawn(async move |cx| {
            let image = read.await;
            if image.is_none() {
                cx.update(|cx| {
                    let previews = cx.global_mut::<Self>();
                    if previews.saved.get(&slot) == Some(&saved) {
                        previews.remove(&slot);
                    }
                });
            }
            image
        })
    }
}

impl Saved {
    /// The slot and picture the file at `path` is named for.
    fn named(path: &Path) -> Option<(Slot, Self)> {
        if path.extension()? != EXTENSION {
            return None;
        }
        let mut parts = path.file_stem()?.to_str()?.split('-');
        let (slot, revision, height) = (parts.next()?, parts.next()?, parts.next()?);
        let length = parts.next().map(str::parse).transpose().ok()?;
        Some((
            Slot(slot.to_owned()),
            Self {
                revision: revision.to_owned(),
                height: height.parse().ok()?,
                length,
            },
        ))
    }
}

/// Write `image` to `path` as a PNG no wider than [`WIDTH`], and answer its
/// size in bytes.
pub fn write(path: &Path, image: &RenderImage) -> Result<u64, String> {
    let size = image.size(0);
    let png = if size.width.0 as u32 > WIDTH {
        let pixels = image.as_bytes(0).unwrap_or_default().to_vec();
        let wide = RgbaImage::from_raw(size.width.0 as u32, size.height.0 as u32, pixels)
            .ok_or("the picture has invalid dimensions")?;
        RenderImage::new(vec![Frame::new(narrowed(wide, WIDTH))]).png()
    } else {
        image.png()
    }
    .map_err(|error| error.to_string())?;
    fs::save(path, &png).map_err(|error| error.to_string())?;
    Ok(png.len() as u64)
}

/// The picture at `path`, no wider than `width`, and its file marked as used
/// now.
pub fn read(path: &Path, width: u32) -> Option<Arc<RenderImage>> {
    let picture = painted(narrowed(image::open(path).ok()?.into_rgba8(), width));
    if let Ok(file) = std::fs::File::options().append(true).open(path) {
        let _ = file.set_modified(SystemTime::now());
    }
    Some(picture)
}

/// `pixels` as gpui paints them, which is as BGRA.
pub fn painted(mut pixels: RgbaImage) -> Arc<RenderImage> {
    for pixel in pixels.pixels_mut() {
        pixel.0.swap(0, 2);
    }
    Arc::new(RenderImage::new(vec![Frame::new(pixels)]))
}

/// `picture` scaled down to `width`, or as it is where it is no wider.
fn narrowed(picture: RgbaImage, width: u32) -> RgbaImage {
    if picture.width() <= width {
        return picture;
    }
    let height = u64::from(picture.height()) * u64::from(width) / u64::from(picture.width());
    imageops::thumbnail(&picture, width, (height as u32).max(1))
}

#[cfg(test)]
#[path = "../../tests/unit/previews.rs"]
mod tests;

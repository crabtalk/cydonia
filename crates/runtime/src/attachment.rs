//! Pictures a message points at, and how an agent is handed one.

use base64::{Engine as _, engine::general_purpose::STANDARD};
use image::{DynamicImage, ImageFormat, ImageResult, imageops::FilterType};
use markdown::BlockKind;
use std::{
    io::Cursor,
    path::{Path, PathBuf},
};

/// The longest edge a picture is sent to an agent at. Larger ones are scaled
/// down on the way out, since a model reads no more than this and the base64
/// of a retina screenshot is megabytes of prompt.
pub const LONG_EDGE: u32 = 1568;

/// A picture written out as PNG bytes.
pub trait Png {
    fn png(&self) -> ImageResult<Vec<u8>>;
}

impl Png for DynamicImage {
    fn png(&self) -> ImageResult<Vec<u8>> {
        let mut out = Cursor::new(Vec::new());
        self.write_to(&mut out, ImageFormat::Png)?;
        Ok(out.into_inner())
    }
}

/// `text` parsed with its picture blocks whose URL `taken` holds lifted out,
/// and those URLs, in order.
pub fn lift_pictures(text: &str, taken: impl Fn(&str) -> bool) -> (markdown::Doc, Vec<String>) {
    let mut doc = markdown::parse(text);
    let mut urls = Vec::new();
    doc.blocks.retain(|block| match &block.kind {
        BlockKind::Image { url, .. } if taken(url) => {
            urls.push(url.clone());
            false
        }
        _ => true,
    });
    (doc, urls)
}

/// Whether a picture's URL is a path on this machine.
fn local(url: &str) -> bool {
    !url.is_empty() && !url.contains("://")
}

/// The local pictures a message points at, in order.
pub fn attached(text: &str) -> Vec<PathBuf> {
    lift_pictures(text, local)
        .1
        .into_iter()
        .map(PathBuf::from)
        .collect()
}

/// Restore local image blocks as composer attachments.
pub fn detach(text: &str) -> (String, Vec<PathBuf>) {
    let (doc, urls) = lift_pictures(text, local);
    let text = match urls.is_empty() {
        true => text.to_owned(),
        false => markdown::serialize(&doc),
    };
    (text, urls.into_iter().map(PathBuf::from).collect())
}

/// A picture as an agent is handed one: base64 and its MIME type. Sent as it
/// is when it is already small and in a format models read, and otherwise
/// scaled to [`LONG_EDGE`] and written as a PNG.
pub fn encode(path: &Path) -> Option<(String, &'static str)> {
    let bytes = std::fs::read(path).ok()?;
    let format = image::guess_format(&bytes).ok()?;
    let picture = image::load_from_memory_with_format(&bytes, format).ok()?;
    let fits = picture.width().max(picture.height()) <= LONG_EDGE;
    let mime = match format {
        ImageFormat::Png => Some("image/png"),
        ImageFormat::Jpeg => Some("image/jpeg"),
        ImageFormat::Gif => Some("image/gif"),
        ImageFormat::WebP => Some("image/webp"),
        _ => None,
    };
    if let (true, Some(mime)) = (fits, mime) {
        return Some((STANDARD.encode(&bytes), mime));
    }
    let picture = match fits {
        true => picture,
        false => picture.resize(LONG_EDGE, LONG_EDGE, FilterType::Lanczos3),
    };
    Some((STANDARD.encode(picture.png().ok()?), "image/png"))
}

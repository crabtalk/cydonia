//! The icon a server gives itself, read and drawn anew as a small PNG.

use crate::attachment::Png as _;
use base64::{Engine as _, prelude::BASE64_STANDARD};
use image::{ImageFormat, ImageReader, Limits};
use reqwest::redirect;
use rmcp::model::Implementation;
use std::{
    hash::{DefaultHasher, Hash as _, Hasher as _},
    io::Cursor,
    time::Duration,
};
use url::Url;

/// What an icon given in place starts with.
const DATA: &str = "data:image/";
/// What comes before the bytes of one.
const BASE64: &str = ";base64,";
/// The most of an icon that is read.
const BYTES: usize = 512 * 1024;
/// The longest edge an icon is read at, and the one it is kept at.
const READ_EDGE: u32 = 4096;
const EDGE: u32 = 64;
/// How long a server is given to send its icon.
const WAIT: Duration = Duration::from_secs(15);

/// Where an icon is read from. An address is on its server's own origin.
pub(super) enum Source {
    Held(String),
    At(Url),
}

impl Source {
    /// The first icon `said` names that can be read: one in place, or at an
    /// address of the origin `server` is at.
    pub(super) fn of(said: &Implementation, server: Option<&str>) -> Option<Self> {
        let origin = server
            .and_then(|server| Url::parse(server).ok())
            .map(|server| server.origin());
        said.icons.as_ref()?.iter().find_map(|icon| {
            if icon.src.starts_with(DATA) {
                let held = icon.src.contains(BASE64) && icon.src.len() <= BYTES * 2;
                return held.then(|| Self::Held(icon.src.clone()));
            }
            let at = Url::parse(&icon.src).ok()?;
            (origin.as_ref()? == &at.origin() && at.has_host()).then_some(Self::At(at))
        })
    }

    /// Names it among a server's icons, to tell when one is another.
    pub(super) fn name(&self) -> String {
        match self {
            Self::Held(held) => {
                let mut hasher = DefaultHasher::new();
                held.hash(&mut hasher);
                format!("{DATA}{:x}", hasher.finish())
            }
            Self::At(at) => at.to_string(),
        }
    }

    /// The icon as a PNG in base64, no edge over [`EDGE`]. `None` where it
    /// cannot be fetched, or is in none of PNG, JPEG and WebP.
    pub(super) async fn read(self) -> Option<String> {
        let bytes = match self {
            Self::Held(held) => BASE64_STANDARD
                .decode(held.split_once(BASE64)?.1.trim())
                .ok()?,
            Self::At(at) => fetch(at).await?,
        };
        tokio::task::spawn_blocking(move || drawn(bytes))
            .await
            .ok()?
    }
}

/// What `at` answers, asked without the server's headers or sign-in.
async fn fetch(at: Url) -> Option<Vec<u8>> {
    let client = reqwest::Client::builder()
        .redirect(redirect::Policy::none())
        .timeout(WAIT)
        .build()
        .ok()?;
    let mut answer = client.get(at).send().await.ok()?;
    if !answer.status().is_success() {
        return None;
    }
    let mut bytes = Vec::new();
    while let Some(chunk) = answer.chunk().await.ok()? {
        bytes.extend_from_slice(&chunk);
        if bytes.len() > BYTES {
            return None;
        }
    }
    Some(bytes)
}

fn drawn(bytes: Vec<u8>) -> Option<String> {
    let mut reader = ImageReader::new(Cursor::new(bytes))
        .with_guessed_format()
        .ok()?;
    let taken = [ImageFormat::Png, ImageFormat::Jpeg, ImageFormat::WebP];
    if !taken.contains(&reader.format()?) {
        return None;
    }
    let mut limits = Limits::default();
    limits.max_image_width = Some(READ_EDGE);
    limits.max_image_height = Some(READ_EDGE);
    reader.limits(limits);
    let icon = reader.decode().ok()?.thumbnail(EDGE, EDGE);
    Some(BASE64_STANDARD.encode(icon.png().ok()?))
}

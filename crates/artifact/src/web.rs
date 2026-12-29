use serde::{Deserialize, Serialize};
use std::{fmt, path::Path};

#[derive(Clone, Copy, Debug, Deserialize, Serialize, PartialEq, Eq)]
pub struct Viewport {
    pub width: u32,
    pub height: u32,
}

impl Default for Viewport {
    fn default() -> Self {
        Self::DESKTOP
    }
}

impl Viewport {
    pub const DESKTOP: Self = Self {
        width: 1440,
        height: 900,
    };
    pub const TABLET: Self = Self {
        width: 768,
        height: 1024,
    };
    pub const PHONE: Self = Self {
        width: 390,
        height: 844,
    };
    pub const WIDESCREEN: Self = Self {
        width: 1920,
        height: 1080,
    };
    pub const STANDARD: Self = Self {
        width: 1440,
        height: 1080,
    };
    pub const PORTRAIT: Self = Self {
        width: 1080,
        height: 1350,
    };
    pub const SQUARE: Self = Self {
        width: 1080,
        height: 1080,
    };
    pub const STORY: Self = Self {
        width: 1080,
        height: 1920,
    };
    pub const SCREENS: [Self; 3] = [Self::DESKTOP, Self::TABLET, Self::PHONE];
    pub const SLIDES: [Self; 2] = [Self::WIDESCREEN, Self::STANDARD];
    /// The sizes a film can be.
    pub const FILMS: [Self; 4] = [Self::WIDESCREEN, Self::PORTRAIT, Self::SQUARE, Self::STORY];
    pub const SOCIAL: [Self; 3] = [Self::PORTRAIT, Self::SQUARE, Self::STORY];

    /// The preset's name; `None` for any other size.
    pub fn name(self) -> Option<&'static str> {
        match self {
            Self::DESKTOP => Some("Desktop"),
            Self::TABLET => Some("Tablet"),
            Self::PHONE => Some("Phone"),
            Self::WIDESCREEN => Some("Widescreen"),
            Self::STANDARD => Some("Standard"),
            Self::PORTRAIT => Some("Portrait"),
            Self::SQUARE => Some("Square"),
            Self::STORY => Some("Story"),
            _ => None,
        }
    }

    /// Whether a page this size is a slide, which has speaker notes.
    pub fn is_slide(self) -> bool {
        Self::SLIDES.contains(&self)
    }

    /// Whether a page is exactly this tall, what is past its height cut off,
    /// rather than as long as its content.
    pub fn is_fixed(self) -> bool {
        self.is_slide() || Self::SOCIAL.contains(&self)
    }
}

impl fmt::Display for Viewport {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{} × {}", self.width, self.height)
    }
}

/// The media type a page is served a file of `path` as, by its extension.
pub fn mime(path: &Path) -> &'static str {
    match path
        .extension()
        .and_then(|extension| extension.to_str())
        .map(str::to_ascii_lowercase)
        .as_deref()
    {
        Some("html" | "htm") => "text/html",
        Some("css") => "text/css",
        Some("js" | "mjs") => "text/javascript",
        Some("json") => "application/json",
        Some("png") => "image/png",
        Some("jpg" | "jpeg") => "image/jpeg",
        Some("gif") => "image/gif",
        Some("svg") => "image/svg+xml",
        Some("webp") => "image/webp",
        Some("avif") => "image/avif",
        Some("ico") => "image/x-icon",
        Some("woff") => "font/woff",
        Some("woff2") => "font/woff2",
        Some("ttf") => "font/ttf",
        Some("otf") => "font/otf",
        Some("mp4") => "video/mp4",
        Some("webm") => "video/webm",
        Some("mp3") => "audio/mpeg",
        Some("wav") => "audio/wav",
        _ => "application/octet-stream",
    }
}

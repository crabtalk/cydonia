//! An artboard as one standalone page: what its `index.html` loads from its
//! own directory written into the page itself.
//!
//! Stylesheets become `<style>`, scripts inline `<script>`, and images, fonts
//! and media — `src`, `poster`, a `<link>`'s `href`, CSS `url()` — data URLs.
//! `@import` is followed. Absolute URLs, `data:` and fragments stay as they
//! are. A reference to a file that is not in the directory is left as it is
//! and named in what [`page`] answers; so is a file a script fetches at run
//! time, which no rewriting of the page can see.

use crate::design::INDEX;
use base64::{Engine as _, engine::general_purpose::STANDARD};
use regex::{Captures, Regex};
use std::{
    path::{Component, Path, PathBuf},
    sync::LazyLock,
};

static STYLESHEET: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r#"(?is)<link\b[^>]*\brel\s*=\s*["']?stylesheet["']?[^>]*>"#).unwrap()
});
static SCRIPT: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r#"(?is)<script\b([^>]*?)\bsrc\s*=\s*["']([^"']+)["']([^>]*)>\s*</script>"#).unwrap()
});
static HREF: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r#"(?is)\bhref\s*=\s*["']([^"']+)["']"#).unwrap());
static LINK: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?is)<link\b[^>]*>").unwrap());
static SOURCE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r#"(?is)(\s)(src|poster)\s*=\s*(["'])([^"']+)["']"#).unwrap());
static URL: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r#"(?i)url\(\s*(["']?)([^"')]+)["']?\s*\)"#).unwrap());
static IMPORT: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r#"(?i)@import\s+(?:url\(\s*)?["']?([^"')\s;]+)["']?\s*\)?\s*([^;]*);"#).unwrap()
});

/// The page at `dir`'s `index.html`, with every file it loads from `dir`
/// written into it. What could not be is pushed onto `left`.
pub(super) fn page(dir: &Path, left: &mut Vec<String>) -> anyhow::Result<String> {
    let html = std::fs::read_to_string(dir.join(INDEX))?;
    let html = STYLESHEET.replace_all(&html, |tag: &Captures| {
        let tag = &tag[0];
        let Some(href) = HREF.captures(tag).map(|href| href[1].to_owned()) else {
            return tag.to_owned();
        };
        match read(dir, Path::new(""), &href) {
            Some((at, bytes)) => {
                let css = style(dir, &at, &String::from_utf8_lossy(&bytes), left);
                format!("<style>{css}</style>")
            }
            None => {
                leave(left, href);
                tag.to_owned()
            }
        }
    });
    let html = SCRIPT.replace_all(&html, |script: &Captures| {
        match read(dir, Path::new(""), &script[2]) {
            Some((_, bytes)) => format!(
                "<script{}{}>{}</script>",
                script[1].trim_end(),
                &script[3],
                String::from_utf8_lossy(&bytes).replace("</script", "<\\/script")
            ),
            None => {
                leave(left, &script[2]);
                script[0].to_owned()
            }
        }
    });
    let html = LINK.replace_all(&html, |tag: &Captures| {
        HREF.replace(&tag[0], |href: &Captures| {
            match data(dir, Path::new(""), &href[1]) {
                Some(url) => format!("href=\"{url}\""),
                None => {
                    leave(left, &href[1]);
                    href[0].to_owned()
                }
            }
        })
        .into_owned()
    });
    let html = SOURCE.replace_all(&html, |source: &Captures| {
        match data(dir, Path::new(""), &source[4]) {
            Some(url) => format!("{}{}={q}{url}{q}", &source[1], &source[2], q = &source[3]),
            None => {
                leave(left, &source[4]);
                source[0].to_owned()
            }
        }
    });
    Ok(urls(dir, Path::new(""), &html, left))
}

/// A stylesheet read from `at` under `dir`: its imports written in, and its
/// `url()`s made data URLs. Relative references resolve against `at`'s
/// directory.
fn style(dir: &Path, at: &Path, css: &str, left: &mut Vec<String>) -> String {
    let base = at.parent().unwrap_or(Path::new("")).to_path_buf();
    let css = IMPORT.replace_all(css, |import: &Captures| {
        match read(dir, &base, &import[1]) {
            Some((inner, bytes)) => {
                let css = style(dir, &inner, &String::from_utf8_lossy(&bytes), left);
                match import[2].trim() {
                    "" => css,
                    media => format!("@media {media}{{{css}}}"),
                }
            }
            None => {
                leave(left, &import[1]);
                import[0].to_owned()
            }
        }
    });
    urls(dir, &base, &css, left)
}

/// Every `url()` in `text` that names a file under `dir`, as a data URL.
fn urls(dir: &Path, base: &Path, text: &str, left: &mut Vec<String>) -> String {
    URL.replace_all(text, |url: &Captures| match data(dir, base, &url[2]) {
        Some(data) => format!("url(\"{data}\")"),
        None => {
            leave(left, &url[2]);
            url[0].to_owned()
        }
    })
    .into_owned()
}

/// Name `reference` among what was left as it was, where it was meant to be a
/// file beside the page.
fn leave(left: &mut Vec<String>, reference: impl AsRef<str>) {
    let reference = reference.as_ref();
    if local(reference) {
        left.push(reference.to_owned());
    }
}

/// `reference` as a data URL, where it is a file under `dir`.
fn data(dir: &Path, base: &Path, reference: &str) -> Option<String> {
    let (at, bytes) = read(dir, base, reference)?;
    Some(format!(
        "data:{};base64,{}",
        mime(&at),
        STANDARD.encode(bytes)
    ))
}

/// The file `reference` names, resolved against `base` inside `dir`, and its
/// bytes. Nothing for an absolute URL, a fragment, `data:`, a path that leaves
/// `dir`, or a file that is not there.
fn read(dir: &Path, base: &Path, reference: &str) -> Option<(PathBuf, Vec<u8>)> {
    if !local(reference) {
        return None;
    }
    let path = reference.split(['?', '#']).next()?;
    let mut at = PathBuf::new();
    for part in base.join(path).components() {
        match part {
            Component::Normal(part) => at.push(part),
            Component::CurDir => {}
            Component::ParentDir => {
                if !at.pop() {
                    return None;
                }
            }
            Component::RootDir | Component::Prefix(_) => return None,
        }
    }
    let bytes = std::fs::read(dir.join(&at)).ok()?;
    Some((at, bytes))
}

/// Whether `reference` names a file beside the page rather than somewhere on
/// the web, in the page, or in itself.
fn local(reference: &str) -> bool {
    let reference = reference.trim();
    !(reference.is_empty()
        || reference.starts_with('#')
        || reference.starts_with("//")
        || reference.starts_with('/')
        || reference.contains("://")
        || reference.starts_with("data:")
        || reference.starts_with("mailto:")
        || reference.starts_with("javascript:"))
}

fn mime(path: &Path) -> &'static str {
    match path
        .extension()
        .and_then(|extension| extension.to_str())
        .map(str::to_ascii_lowercase)
        .as_deref()
    {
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

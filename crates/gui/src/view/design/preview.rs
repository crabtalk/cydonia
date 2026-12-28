#[cfg(not(target_os = "linux"))]
use crate::view::kit::web::console::ConsoleLog;
use crate::{
    model::{
        media::Png as _,
        previews::{self, Slot},
    },
    view::kit::web::{Navigation, WebPresentation},
};
use artifact::{
    canvas::web::Source,
    design::{Artboard, pptx::Text},
    web::Viewport,
};
use bezel::gpui::{
    App, AppContext as _, AsyncApp, Entity, Pixels, RenderImage, Size, Subscription, Window, div,
    prelude::*, px, size,
};
use browser::{WebView, WebViewEvent};
#[cfg(not(target_os = "linux"))]
use std::cell::RefCell;
use std::{path::Path, rc::Rc, sync::Arc, time::Duration};

const MAX_PREVIEW_PIXELS: f64 = 12_000_000.;
const PREVIEW_HEIGHT: u32 = 8192;
/// The step in a picture's width up to the one it is kept at.
const READ_STEP: u32 = 256;
const EVAL: Duration = Duration::from_secs(2);
const LIFT: Duration = Duration::from_secs(10);
const TEXTS: &str = include_str!("texts.js");

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub(super) struct Revision {
    pub(super) artboard: String,
    /// What names the content of the artboard's files.
    pub(super) version: String,
    viewport: (u32, u32),
}

impl Revision {
    pub(super) fn new(artboard: &Artboard, version: String, viewport: Viewport) -> Self {
        Self {
            artboard: artboard.id.clone(),
            version,
            viewport: (viewport.width, viewport.height),
        }
    }

    /// Whether `other` is the same artboard at the same viewport, whatever its
    /// files hold.
    pub(super) fn same_page(&self, other: &Self) -> bool {
        self.artboard == other.artboard && self.viewport == other.viewport
    }

    /// Where the picture of the artboard's page is kept, for a design in
    /// `folder`.
    pub(super) fn slot(&self, folder: &Path) -> Slot {
        let (width, height) = self.viewport;
        // The directory: its `index.html` on a canvas has a picture of its own.
        Slot::new(&folder.join(&self.artboard), Viewport { width, height })
    }
}

#[derive(Clone)]
pub(crate) struct LiveArtboard {
    pub(crate) browser: Entity<WebView>,
    #[cfg(not(target_os = "linux"))]
    pub(crate) console: Rc<RefCell<ConsoleLog>>,
    navigation: Navigation,
    _events: Rc<Subscription>,
}

pub(crate) fn host(browser: Entity<WebView>) -> impl IntoElement {
    div()
        .absolute()
        .right_0()
        .bottom_0()
        .size(px(1.))
        .opacity(0.01)
        .child(browser)
}

pub(crate) fn open(
    folder: &Path,
    artboard: &Artboard,
    viewport: Viewport,
    interactive: bool,
    window: &mut Window,
    cx: &mut App,
) -> Result<LiveArtboard, String> {
    let path = folder.join(artboard.path());
    let directory = path.parent().ok_or("Artboard directory is missing")?;
    if !directory.starts_with(folder) || !path.is_file() {
        return Err("Waiting for index.html".into());
    }
    let url = Source::try_from(artboard.path())?.resolve(folder)?.url;
    let browser = cx.new(|cx| {
        let page = WebView::new(url, window, cx)
            .with_read_access(directory.to_path_buf())
            .with_console();
        if interactive {
            page.with_pinch_zoom()
        } else {
            page
        }
    });
    browser.present(viewport, interactive, window, cx)?;
    #[cfg(not(target_os = "linux"))]
    let console = Rc::new(RefCell::new(ConsoleLog::default()));
    #[cfg(not(target_os = "linux"))]
    let log = console.clone();
    let navigation = Navigation::default();
    let load = navigation.clone();
    let events = cx.subscribe(
        &browser,
        move |browser, event: &WebViewEvent, cx| match event {
            #[cfg(not(target_os = "linux"))]
            WebViewEvent::Console(message) => log.borrow_mut().push(message.clone()),
            WebViewEvent::Load(state) => load.update(*state, browser.read(cx)),
            _ => {}
        },
    );
    Ok(LiveArtboard {
        browser,
        #[cfg(not(target_os = "linux"))]
        console,
        navigation,
        _events: Rc::new(events),
    })
}

impl LiveArtboard {
    pub(super) fn is_ready(&self, cx: &App) -> bool {
        let browser = self.browser.read(cx);
        self.navigation.ready(browser)
    }

    pub(crate) async fn ready(&self, cx: &mut AsyncApp) -> Result<(), String> {
        self.navigation.settled(&self.browser, cx).await
    }

    pub(super) async fn preview(
        &self,
        viewport: Viewport,
        requested_width: u32,
        cx: &mut AsyncApp,
    ) -> Result<Preview, String> {
        self.ready(cx).await?;
        let height = match viewport.is_fixed() {
            true => viewport.height,
            false => self
                .browser
                .read_with(cx, |browser, cx| {
                    browser.eval::<u32>(
                        "Math.max(document.documentElement.scrollHeight, innerHeight)",
                        EVAL,
                        cx,
                    )
                })
                .await
                .map_err(|error| error.to_string())?,
        };
        let mut assembled = None;
        let mut top = 0;
        while top < height {
            // Keep the configured viewport so height media queries and vh units
            // resolve the same way here and in the interactive artboard.
            let scroll = format!(
                "(() => {{
                    document.documentElement.style.setProperty('scroll-snap-type', 'none', 'important');
                    window.scrollTo({{ top: {top}, behavior: 'instant' }});
                    return Math.round(window.scrollY);
                }})()",
            );
            let offset = self
                .browser
                .read_with(cx, |browser, cx| browser.eval::<u32>(&scroll, EVAL, cx))
                .await
                .map_err(|error| error.to_string())?;
            let bottom = offset.saturating_add(viewport.height).min(height);
            if offset > top || bottom <= top {
                return Err("Could not scroll to the end of the artboard".into());
            }
            let screenshot = self
                .browser
                .read_with(cx, |browser, cx| browser.snapshot(cx))
                .await?;
            let width = assembled.as_ref().map_or_else(
                || {
                    Widths { viewport, height }
                        .limited(requested_width.min(screenshot.size(0).width.0 as u32))
                },
                image::RgbaImage::width,
            );
            let scaled = |length| {
                (u64::from(length) * u64::from(width) / u64::from(viewport.width))
                    .min(u64::from(PREVIEW_HEIGHT)) as u32
            };
            let target_y = scaled(top);
            let target_rows = scaled(bottom)
                .max(u32::from(bottom == height))
                .saturating_sub(target_y);
            if target_rows == 0 {
                top = bottom;
                continue;
            }
            let output_height = scaled(height).max(1);
            let to_px = move |length, rows| {
                (u64::from(length) * u64::from(rows) / u64::from(viewport.height)) as u32
            };
            assembled = Some(
                cx.background_executor()
                    .spawn(async move {
                        let size = screenshot.size(0);
                        let (columns, rows) = (size.width.0 as u32, size.height.0 as u32);
                        let strip = image::RgbaImage::from_raw(
                            columns,
                            rows,
                            screenshot
                                .as_bytes(0)
                                .ok_or("Artboard snapshot is empty")?
                                .to_vec(),
                        )
                        .ok_or("Artboard snapshot has invalid dimensions")?;
                        let start = to_px(top - offset, rows);
                        let end = to_px(bottom - offset, rows);
                        let crop = image::imageops::crop_imm(
                            &strip,
                            0,
                            start,
                            columns,
                            (end - start).max(1),
                        );
                        let mut assembled = assembled
                            .unwrap_or_else(|| image::RgbaImage::new(width, output_height));
                        let resized = image::imageops::thumbnail(&*crop, width, target_rows);
                        image::imageops::replace(&mut assembled, &resized, 0, i64::from(target_y));
                        Ok::<_, String>(assembled)
                    })
                    .await?,
            );
            top = bottom;
        }
        Ok(Preview {
            height,
            image: Arc::new(RenderImage::new(vec![image::Frame::new(
                assembled.ok_or("Artboard snapshot is empty")?,
            )])),
        })
    }
}

impl LiveArtboard {
    /// The page's text, and the page as a PNG without it.
    pub(super) async fn lifted(
        &self,
        viewport: Viewport,
        cx: &mut AsyncApp,
    ) -> Result<(Vec<Text>, Vec<u8>), String> {
        self.ready(cx).await?;
        let texts = self
            .browser
            .read_with(cx, |browser, cx| browser.eval::<Vec<Text>>(TEXTS, LIFT, cx))
            .await
            .map_err(|error| error.to_string())?;
        let picture = self.preview(viewport, u32::MAX, cx).await?.image;
        Ok((texts, picture.png().map_err(|error| error.to_string())?))
    }
}

pub(super) struct Preview {
    pub(super) height: u32,
    pub(super) image: Arc<RenderImage>,
}

/// How wide the picture of a page `height` tall is made.
pub(super) struct Widths {
    pub(super) viewport: Viewport,
    pub(super) height: u32,
}

impl Widths {
    /// The width drawn at `zoom`, on a display of `scale_factor`. Past the
    /// width a picture is kept at, where each width is a render of the page,
    /// it doubles.
    pub(super) fn drawn(&self, zoom: f32, scale_factor: f32) -> u32 {
        let viewport = self.viewport;
        let native_width = viewport.width as f32 * scale_factor;
        let wanted = (native_width * zoom).ceil() as u32;
        let base = viewport.width.min(previews::WIDTH);
        let bucket = if wanted <= base {
            wanted.next_multiple_of(READ_STEP).min(base)
        } else {
            base * wanted.div_ceil(base).next_power_of_two()
        };
        self.limited(bucket.min(native_width.ceil() as u32))
    }

    /// The width a picture is kept at.
    pub(super) fn kept(&self) -> u32 {
        self.limited(self.viewport.width.min(previews::WIDTH))
    }

    fn limited(&self, requested_width: u32) -> u32 {
        let ratio = f64::from(self.viewport.width) / f64::from(self.height.max(1));
        requested_width
            .min((ratio * f64::from(PREVIEW_HEIGHT)) as u32)
            .min((ratio * MAX_PREVIEW_PIXELS).sqrt() as u32)
            .max(1)
    }
}

pub(super) fn fit(viewport: Viewport, available: Size<Pixels>) -> Size<Pixels> {
    let scale = (available.width.as_f32() / viewport.width as f32)
        .min(available.height.as_f32() / viewport.height as f32)
        .clamp(0., 1.);
    size(
        px(viewport.width as f32 * scale),
        px(viewport.height as f32 * scale),
    )
}

#[cfg(test)]
#[path = "../../../tests/unit/design_preview.rs"]
mod tests;

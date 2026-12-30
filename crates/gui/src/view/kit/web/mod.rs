use crate::view::kit::{
    canvas,
    menu::{self, Act},
};
use artifact::web::Viewport;
use bezel::{
    gpui::{
        App, AsyncApp, Context, Div, Entity, Pixels, Size, Stateful, Window, div, prelude::*, px,
        size,
    },
    theme::Theme,
    ui::{
        icons::{self, Icon, glyph},
        menu::Item,
        tooltip::{Tooltip, TooltipExt as _},
        widgets::Controls as _,
    },
};
use browser::{LoadState, Presentation, WebView};
use std::{cell::Cell, rc::Rc, time::Duration};

const INITIAL_DOCUMENT: &str = "about:blank";
/// How long a page is given to load.
const WAIT: Duration = Duration::from_secs(12);
/// How long a page is given to answer a script.
const EVAL: Duration = Duration::from_secs(2);
const STEP: Duration = Duration::from_millis(50);
/// Resolves once the page's loaded pictures are decoded and its fonts are
/// ready. WebKit decodes a large picture after the load finishes, so a
/// snapshot taken at the load can miss it. A snapshot waits for WebKit's next
/// screen update, which draws what is decoded by then.
const PAINTED: &str = "Promise.all([...document.images]
    .filter(image => image.complete && image.naturalWidth > 0)
    .map(image => image.decode().catch(() => null)))
  .then(() => document.fonts.ready)
  .then(() => true)";

pub(crate) mod app;
pub(crate) mod console;
pub(crate) mod running;
pub(crate) mod stills;

#[derive(Clone, Default)]
pub(crate) struct Navigation(Rc<Cell<bool>>);

impl Navigation {
    pub(crate) fn update(&self, state: LoadState, page: &WebView) {
        // WebKit completes an initial about:blank navigation before opening
        // a local file with read access.
        self.0.set(
            state == LoadState::Finished
                && page.location().is_some_and(|url| url != INITIAL_DOCUMENT),
        );
    }

    pub(crate) fn reset(&self) {
        self.0.set(false);
    }

    pub(crate) fn ready(&self, page: &WebView) -> bool {
        self.0.get() && !page.is_loading() && page.can_evaluate()
    }

    /// Answered once `browser`'s page is loaded and laid out, and what it
    /// loaded is ready to be drawn, so that a snapshot holds it.
    pub(crate) async fn settled(
        &self,
        browser: &Entity<WebView>,
        cx: &mut AsyncApp,
    ) -> Result<(), String> {
        let mut waited = Duration::ZERO;
        loop {
            let ready = browser.read_with(cx, |page, _| {
                if let Some(error) = &page.error {
                    return Err(error.clone());
                }
                Ok(self.ready(page))
            })?;
            // The paint after the one that builds a page puts it in the
            // window: until then it has no width, and no picture is taken of
            // it.
            if ready {
                let wide = browser
                    .read_with(cx, |page, cx| page.eval::<f64>("innerWidth", EVAL, cx))
                    .await
                    .map_err(|error| error.to_string())?;
                if wide > 0. {
                    break;
                }
            }
            if waited >= WAIT {
                return Err("The page took too long to load".into());
            }
            cx.background_executor().timer(STEP).await;
            waited += STEP;
        }
        // A page whose pictures never decode is taken as it is drawn.
        let _ = browser
            .read_with(cx, |page, cx| page.eval_async::<bool>(PAINTED, EVAL, cx))
            .await;
        Ok(())
    }
}

pub(crate) trait WebPresentation {
    fn present(
        &self,
        viewport: Viewport,
        interactive: bool,
        window: &mut Window,
        cx: &mut App,
    ) -> Result<(), String>;
}

impl WebPresentation for Entity<WebView> {
    fn present(
        &self,
        viewport: Viewport,
        interactive: bool,
        window: &mut Window,
        cx: &mut App,
    ) -> Result<(), String> {
        let viewport = browser::Viewport::try_from(size(
            px(viewport.width as f32),
            px(viewport.height as f32),
        ))
        .map_err(|error| error.to_string())?;
        self.update(cx, |page, cx| {
            page.set_presentation(
                Some(Presentation {
                    viewport,
                    interactive,
                }),
                window,
                cx,
            )
        })
        .map_err(|error| error.to_string())
    }
}

/// `browser` out of sight, but in the window, which it is drawn and answers
/// scripts only in.
pub(crate) fn host(browser: Entity<WebView>) -> impl IntoElement {
    div()
        .absolute()
        .right_0()
        .bottom_0()
        .size(px(1.))
        .opacity(0.01)
        .child(browser)
}

/// The size `viewport` is shown at in `available`, never larger than it is.
pub(crate) fn fit(viewport: Viewport, available: Size<Pixels>) -> Size<Pixels> {
    let scale = (available.width.as_f32() / viewport.width as f32)
        .min(available.height.as_f32() / viewport.height as f32)
        .clamp(0., 1.);
    size(
        px(viewport.width as f32 * scale),
        px(viewport.height as f32 * scale),
    )
}

/// How a viewport is shown: the mark of its device or its shape, and its preset name or, for
/// any other size, its dimensions.
pub(crate) trait ViewportLook {
    fn icon(self) -> Icon;
    fn title(self) -> String;
}

impl ViewportLook for Viewport {
    fn icon(self) -> Icon {
        match self {
            Viewport::TABLET => glyph::Tablet.into(),
            Viewport::PHONE | Viewport::STORY => glyph::Smartphone.into(),
            Viewport::WIDESCREEN | Viewport::STANDARD => glyph::RectangleHorizontal.into(),
            Viewport::PORTRAIT => glyph::RectangleVertical.into(),
            Viewport::SQUARE => glyph::Square.into(),
            _ => glyph::Monitor.into(),
        }
    }

    fn title(self) -> String {
        self.name().map_or_else(|| self.to_string(), str::to_owned)
    }
}

/// `viewport`'s mark and name: the trigger of the menu it is picked from, for
/// a glass surface.
pub(crate) fn viewport_button(
    id: &'static str,
    theme: &Theme,
    viewport: Viewport,
    tooltip: &'static str,
) -> Stateful<Div> {
    let icon = icons::icon(viewport.icon())
        .size(px(14.))
        .text_color(theme.text_muted);
    theme
        .select_trigger_with(Some(icon), viewport.title())
        .id(id)
        .rounded(px(Theme::surface_radius()))
        .border_0()
        .py(px(0.))
        .h(px(canvas::CORNER_HEIGHT))
        .w(px(144.))
        .with_tooltip(move |window, cx| Tooltip::text(tooltip, window, cx))
}

/// The rows a viewport is picked from: the screens, then the slide and the
/// social sizes in submenus. The one picked is handed to `pick`.
pub(crate) fn viewport_rows<V: 'static>(
    current: Option<Viewport>,
    disabled: bool,
    pick: impl Fn(&mut V, Viewport, &mut Window, &mut Context<V>) + 'static,
) -> Vec<(Item, Act<V>)> {
    let pick = Rc::new(pick);
    let rows = |sizes: &[Viewport]| size_rows(sizes, current, disabled, &pick);
    menu::sections([
        rows(&Viewport::SCREENS),
        vec![
            menu::submenu("Slides", glyph::Presentation, rows(&Viewport::SLIDES)),
            menu::submenu("Social", glyph::Image, rows(&Viewport::SOCIAL)),
        ],
    ])
}

/// A row for each of `sizes`, `current` ticked.
pub(crate) fn size_rows<V: 'static, P>(
    sizes: &[Viewport],
    current: Option<Viewport>,
    disabled: bool,
    pick: &Rc<P>,
) -> Vec<(Item, Act<V>)>
where
    P: Fn(&mut V, Viewport, &mut Window, &mut Context<V>) + 'static,
{
    sizes
        .iter()
        .map(|&viewport| {
            let pick = pick.clone();
            menu::row(
                Item::action(viewport.title())
                    .with_icon(viewport.icon())
                    .with_inline_description(viewport.to_string())
                    .checked(current == Some(viewport))
                    .disabled(disabled),
                move |this: &mut V, window, cx| pick(this, viewport, window, cx),
            )
        })
        .collect()
}

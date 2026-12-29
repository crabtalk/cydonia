//! A film's page: `host.html`, which draws the film at a time, each shot's
//! page in a frame of its own. What it asks for is answered from the film's
//! directory on its project's machine.

use crate::{
    model::{
        host::Host,
        project::Machine,
        workspace::{Entry, Workspace},
    },
    view::kit::web::{Navigation, WebPresentation as _},
};
use artifact::{
    film::{self, Film},
    web::{self, Viewport},
};
use bezel::gpui::{
    App, AppContext as _, AsyncApp, Entity, Point, RenderImage, Subscription, Window,
};
use browser::{ConsoleLevel, Request, Response, WebView, WebViewEvent};
use percent_encoding::percent_decode_str;
use serde_json::json;
use std::{
    cell::RefCell,
    collections::HashMap,
    path::PathBuf,
    rc::Rc,
    sync::{
        Arc,
        atomic::{AtomicU64, Ordering},
    },
    time::Duration,
};
use url::Url;

const HOST: &str = include_str!("host.html");
/// What the page and its shots are served on, `cydonia-film://film/`. A shot
/// is at `<version>/<shot>/<take>/`, so a changed one is read afresh, with
/// everything beside it.
const SCHEME: &str = "cydonia-film";
/// How long a shot is given to load and draw.
const DRAW: Duration = Duration::from_secs(12);
const EVAL: Duration = Duration::from_secs(2);

static NEXT: AtomicU64 = AtomicU64::new(1);

/// Where a film's files are: its directory, on its project's machine.
#[derive(Clone)]
pub(super) struct Folder {
    pub(super) machine: Machine,
    pub(super) path: PathBuf,
}

impl Folder {
    /// The directory of the film `entry` names; `None` once its project is
    /// closed.
    pub(super) fn of(entry: &Entry, workspace: &Workspace) -> Option<Self> {
        let project = workspace.project(entry.project)?;
        Some(Self {
            machine: project.machine,
            path: project.root().film_dir(&entry.id).ok()?,
        })
    }
}

/// Something in a shot's picture.
#[derive(Clone, Debug, PartialEq, serde::Deserialize)]
pub(super) struct Element {
    /// What its page finds it by.
    pub(super) selector: String,
    /// What it says, cut short.
    pub(super) text: String,
}

#[derive(Clone)]
pub(super) struct Reel {
    pub(super) browser: Entity<WebView>,
    navigation: Navigation,
    /// Apart from every other page's, whose files the engine may have kept.
    id: u64,
    /// The film as the page was last given it.
    loaded: Rc<RefCell<String>>,
    /// Why a shot did not draw, by the start of its files' addresses.
    trouble: Rc<RefCell<HashMap<String, String>>>,
    _events: Rc<Subscription>,
}

impl Reel {
    /// The page of a film `size` in `folder`; `offscreen` for one that is
    /// pictured and not looked at. The window draws it all the same.
    pub(super) fn open(
        folder: Folder,
        size: Viewport,
        offscreen: bool,
        window: &mut Window,
        cx: &mut App,
    ) -> Result<Self, String> {
        let browser = cx.new(|cx| {
            WebView::new(format!("{SCHEME}://film/"), window, cx)
                .with_scheme(SCHEME)
                .with_console()
        });
        browser.present(size, false, window, cx)?;
        if offscreen {
            browser
                .update(cx, |page, cx| page.set_offscreen(true, window, cx))
                .map_err(|error| error.to_string())?;
        }
        let navigation = Navigation::default();
        let trouble = Rc::<RefCell<HashMap<String, String>>>::default();
        let (load, troubled) = (navigation.clone(), trouble.clone());
        let events = cx.subscribe(
            &browser,
            move |browser, event: &WebViewEvent, cx| match event {
                WebViewEvent::Load(state) => load.update(*state, browser.read(cx)),
                WebViewEvent::Console(message) if message.level == ConsoleLevel::Error => {
                    let Some(address) = Address::of(&message.source) else {
                        return;
                    };
                    let said = message.text.lines().next().unwrap_or_default().to_owned();
                    troubled.borrow_mut().entry(address.take).or_insert(said);
                    browser.update(cx, |_, cx| cx.notify());
                }
                WebViewEvent::Request(request) => {
                    answer(request.clone(), &folder, &troubled, &browser, cx);
                }
                _ => {}
            },
        );
        Ok(Self {
            browser,
            navigation,
            id: NEXT.fetch_add(1, Ordering::Relaxed),
            loaded: Rc::default(),
            trouble,
            _events: Rc::new(events),
        })
    }

    /// Lay the page out at `size`.
    pub(super) fn present(
        &self,
        size: Viewport,
        window: &mut Window,
        cx: &mut App,
    ) -> Result<(), String> {
        self.browser.present(size, false, window, cx)
    }

    /// `film` as the page takes it.
    pub(super) fn spec(&self, film: &Film) -> String {
        let shots: Vec<_> = (0..film.shots.len())
            .map(|ix| {
                let shot = &film.shots[ix];
                json!({
                    "src": format!("/{}/{}", self.take(film, ix), film::INDEX),
                    "start": film.start(ix), "length": shot.length, "made": shot.take.length,
                    "width": shot.take.size.width, "height": shot.take.size.height,
                })
            })
            .collect();
        json!({ "size": [film.size.width, film.size.height], "shots": shots }).to_string()
    }

    /// Where the files of shot `ix`'s take are served, from the page's root.
    fn take(&self, film: &Film, ix: usize) -> String {
        let shot = &film.shots[ix];
        let revision = shot.take.revision.as_deref().unwrap_or_default();
        format!("{}-{revision}/{}/{}", self.id, shot.id, shot.take.id)
    }

    /// Why shot `ix` of `film` did not draw, where it did not.
    pub(super) fn trouble(&self, film: &Film, ix: usize) -> Option<String> {
        self.trouble.borrow().get(&self.take(film, ix)).cloned()
    }

    /// Draw `film` at `at` milliseconds, and answer once it is; `still` waits
    /// for its pictures too, for a snapshot, and fails where the shot there did
    /// not draw. What is asked last is drawn.
    pub(super) async fn show(
        &self,
        film: &Film,
        at: u32,
        still: bool,
        cx: &mut AsyncApp,
    ) -> Result<(), String> {
        let spec = self.spec(film);
        if *self.loaded.borrow() != spec {
            self.navigation.settled(&self.browser, cx).await?;
            self.browser
                .read_with(cx, |page, cx| {
                    page.eval::<bool>(&format!("film.load({spec})"), EVAL, cx)
                })
                .await
                .map_err(|error| error.to_string())?;
            *self.loaded.borrow_mut() = spec;
        }
        self.browser
            .read_with(cx, |page, cx| {
                page.eval_async::<Option<String>>(&format!("film.seek({at}, {still})"), DRAW, cx)
            })
            .await
            .map_err(|error| error.to_string())?
            .filter(|_| still)
            .map_or(Ok(()), Err)
    }

    /// Play on from `at` milliseconds, which [`Self::show`] has drawn.
    pub(super) async fn play(&self, at: u32, cx: &mut AsyncApp) -> Result<(), String> {
        self.browser
            .read_with(cx, |page, cx| {
                page.eval::<bool>(&format!("film.play({at})"), EVAL, cx)
            })
            .await
            .map(|_| ())
            .map_err(|error| error.to_string())
    }

    /// Mark the element at `at`, each a share of the picture's size, on the
    /// frame shown, and answer what it is; `None`, with nothing marked, where
    /// there is none. `line` is the mark's width in the film's pixels, and
    /// `faint` marks one only pointed at.
    pub(super) async fn point(
        &self,
        at: Point<f32>,
        line: f32,
        faint: bool,
        cx: &mut AsyncApp,
    ) -> Option<Element> {
        self.browser
            .read_with(cx, |page, cx| {
                let point = format!("film.point({}, {}, {line}, {faint})", at.x, at.y);
                page.eval::<Option<Element>>(&point, EVAL, cx)
            })
            .await
            .ok()?
    }

    /// Take the mark [`Self::point`] made off.
    pub(super) fn unmark(&self, cx: &mut App) {
        let unmarked = self
            .browser
            .update(cx, |page, cx| page.eval::<bool>("film.unmark()", EVAL, cx));
        cx.spawn(async move |_| unmarked.await.ok()).detach();
    }

    /// `film` at `at` milliseconds, at its own size. A failure names the shot.
    pub(super) async fn frame(
        &self,
        film: &Film,
        at: u32,
        cx: &mut AsyncApp,
    ) -> Result<Arc<RenderImage>, String> {
        let ix = film.shot_at(at).ok_or("The film has no shots")?;
        self.picture(film, ix, at, film.size.width, cx)
            .await
            .map_err(|error| format!("Shot {}, {}: {error}", ix + 1, film.shots[ix].title))
    }

    /// Shot `ix` of `film` at `at` milliseconds of the film, `width` pixels
    /// wide, or why it did not draw.
    pub(super) async fn picture(
        &self,
        film: &Film,
        ix: usize,
        at: u32,
        width: u32,
        cx: &mut AsyncApp,
    ) -> Result<Arc<RenderImage>, String> {
        let shown = self.show(film, at, true, cx).await;
        if let Some(trouble) = self.trouble(film, ix) {
            return Err(trouble);
        }
        shown?;
        self.browser
            .read_with(cx, |page, cx| page.snapshot_at(width, cx))
            .await
    }
}

/// What a URL of [`SCHEME`] names.
struct Address {
    /// `<version>/<shot>/<take>`.
    take: String,
    /// The file, from the film's directory.
    file: PathBuf,
    /// The file, from the take's.
    name: String,
}

impl Address {
    /// `None` for the page itself, and for what is in no take.
    fn of(url: &str) -> Option<Self> {
        let url = Url::parse(url).ok()?;
        let parts: Vec<String> = url
            .path_segments()?
            .map(|part| Some(percent_decode_str(part).decode_utf8().ok()?.into_owned()))
            .collect::<Option<_>>()?;
        // A decoded part is one name, never a way out of the directory.
        let sound = |part: &String| {
            !part.is_empty() && part != "." && part != ".." && !part.contains(['/', '\\', '\0'])
        };
        if parts.len() < 4 || !parts.iter().all(sound) {
            return None;
        }
        Some(Self {
            take: parts[..3].join("/"),
            file: parts[1..].iter().collect(),
            name: parts[3..].join("/"),
        })
    }
}

/// Answer a page's `request`, noting a file of a shot's that is not there.
fn answer(
    request: Request,
    folder: &Folder,
    trouble: &Rc<RefCell<HashMap<String, String>>>,
    browser: &Entity<WebView>,
    cx: &mut App,
) {
    let Some(address) = Address::of(&request.url) else {
        let host = Url::parse(&request.url).is_ok_and(|url| url.path() == "/");
        request.respond(match host {
            true => Response {
                status: 200,
                content_type: Some("text/html".into()),
                body: HOST.into(),
            },
            false => Response::status(404),
        });
        return;
    };
    let (machine, path) = (folder.machine, folder.path.join(&address.file));
    let (trouble, browser) = (trouble.clone(), browser.downgrade());
    cx.spawn(async move |cx| {
        let response = match Host::read(cx, machine, path.clone(), u64::MAX).await {
            Ok(body) => Response {
                status: 200,
                content_type: Some(web::mime(&path).into()),
                body,
            },
            Err(_) => {
                let said = match address.name == film::INDEX {
                    true => "It has no page yet".to_owned(),
                    false => format!("{} is missing from its folder", address.name),
                };
                trouble.borrow_mut().entry(address.take).or_insert(said);
                let _ = browser.update(cx, |_, cx| cx.notify());
                Response::status(404)
            }
        };
        request.respond(response);
    })
    .detach();
}

//! A film's page: `host.html`, which draws the film at a time, each shot's
//! page in a frame of its own. What it asks for is answered from the film's
//! directory on its project's machine.

use crate::{
    model::{
        host::Host,
        previews,
        project::Machine,
        workspace::{Entry, Workspace},
    },
    view::kit::web::{Navigation, WebPresentation as _},
};
use artifact::{
    film::{
        self, Film,
        media::{self, File},
        sound,
    },
    web::{self, Viewport},
};
use base64::{Engine as _, prelude::BASE64_STANDARD};
use bezel::gpui::{
    App, AppContext as _, AsyncApp, Entity, Point, RenderImage, Subscription, Window,
};
use browser::{ConsoleLevel, Request, Response, WebView, WebViewEvent};
use percent_encoding::{NON_ALPHANUMERIC, percent_decode_str, utf8_percent_encode};
use serde_json::json;
use std::{
    cell::RefCell,
    collections::{BTreeSet, HashMap},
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
/// everything beside it, and a file brought into the film at
/// `<version>/media/` or `<version>/sounds/`.
const SCHEME: &str = "cydonia-film";
/// How long a shot is given to load and draw.
const DRAW: Duration = Duration::from_secs(12);
const EVAL: Duration = Duration::from_secs(2);
/// How long the film's sounds are given to be read and mixed, and a file to
/// be read and pictured.
const MIX: Duration = Duration::from_secs(60);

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

/// What a sound's file holds.
#[derive(Clone, Debug, Default, serde::Deserialize)]
pub(super) struct Recorded {
    pub(super) seconds: f32,
    /// How loud it is along it, from its start to its end, each out of its
    /// loudest.
    pub(super) peaks: Vec<f32>,
    /// Why it does not play.
    pub(super) error: Option<String>,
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
    /// pictured and not looked at, which no view draws: a window keeps what it
    /// drew last until it draws again, and with it the page.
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
        let captions: Vec<_> = film
            .captions
            .iter()
            .filter(|caption| !caption.words.trim().is_empty())
            .filter_map(|caption| {
                let on = film.cue(caption)?;
                Some(json!({ "start": on.start, "end": on.end, "words": caption.words }))
            })
            .collect();
        let sounds: Vec<_> = film
            .soundtrack()
            .map(|(sound, on)| {
                json!({
                    "src": self.sound(film, &sound.file),
                    "file": sound.file, "kind": sound.kind.key(),
                    "start": on.start, "end": on.end,
                    "volume": sound.volume, "under": sound.under_voice,
                })
            })
            .collect();
        json!({
            "size": [film.size.width, film.size.height], "shots": shots,
            "captions": captions, "sounds": sounds,
        })
        .to_string()
    }

    /// Where sound file `file` is served, from the page's root.
    fn sound(&self, film: &Film, file: &str) -> String {
        let version = film.sounds_revision.as_deref().unwrap_or_default();
        self.brought(version, sound::DIR, file)
    }

    /// Where file `name` of `dir` is served at `version`, from the page's root.
    fn brought(&self, version: &str, dir: &str, name: &str) -> String {
        let name = utf8_percent_encode(name, NON_ALPHANUMERIC);
        format!("/{}-{version}/{dir}/{name}", self.id)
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

    async fn load(&self, film: &Film, cx: &mut AsyncApp) -> Result<(), String> {
        let spec = self.spec(film);
        if *self.loaded.borrow() == spec {
            return Ok(());
        }
        self.navigation.settled(&self.browser, cx).await?;
        self.browser
            .read_with(cx, |page, cx| {
                page.eval::<bool>(&format!("film.load({spec})"), EVAL, cx)
            })
            .await
            .map_err(|error| error.to_string())?;
        *self.loaded.borrow_mut() = spec;
        Ok(())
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
        self.load(film, cx).await?;
        self.browser
            .read_with(cx, |page, cx| {
                page.eval_async::<Option<String>>(&format!("film.seek({at}, {still})"), DRAW, cx)
            })
            .await
            .map_err(|error| error.to_string())?
            .filter(|_| still)
            .map_or(Ok(()), Err)
    }

    /// Play on from `at` milliseconds, which [`Self::show`] has drawn, with its
    /// sounds; answers once it does, with when it began by the computer's
    /// clock, or `None` where it was stopped before. A film without sounds
    /// keeps in step with the page that answered `began`.
    async fn play(
        &self,
        at: u32,
        began: Option<f64>,
        cx: &mut AsyncApp,
    ) -> Result<Option<f64>, String> {
        self.browser
            .read_with(cx, |page, cx| {
                let play = format!("film.play({at}, {})", json!(began));
                page.eval_async::<Option<f64>>(&play, DRAW, cx)
            })
            .await
            .map_err(|error| error.to_string())
    }

    /// Play `reels` on from `at` milliseconds, in step: the first alone has
    /// sounds, and the others begin when those are heard.
    pub(super) async fn play_together(
        reels: &[Self],
        at: u32,
        cx: &mut AsyncApp,
    ) -> Result<(), String> {
        let Some((first, others)) = reels.split_first() else {
            return Ok(());
        };
        let began = first.play(at, None, cx).await?;
        for reel in others {
            reel.play(at, began, cx).await?;
        }
        Ok(())
    }

    /// A picture of `file`, a picture or a recording, at most `width` pixels
    /// wide, with a recording's length in milliseconds.
    pub(super) async fn still(
        &self,
        file: &File,
        width: u32,
        cx: &mut AsyncApp,
    ) -> Result<(Arc<RenderImage>, Option<u32>), String> {
        #[derive(serde::Deserialize)]
        struct Still {
            png: String,
            seconds: Option<f64>,
        }
        self.navigation.settled(&self.browser, cx).await?;
        let src = self.brought(&file.revision, file.kind.dir(), &file.name);
        let recording = file.kind == media::Kind::Recording;
        let still = self
            .browser
            .read_with(cx, |page, cx| {
                let still = format!("film.still({}, {width}, {recording})", json!(src));
                page.eval_async::<Still>(&still, MIX, cx)
            })
            .await
            .map_err(|error| error.to_string())?;
        let png = BASE64_STANDARD
            .decode(still.png)
            .map_err(|error| error.to_string())?;
        let picture = image::load_from_memory(&png).map_err(|error| error.to_string())?;
        Ok((
            previews::painted(picture.into_rgba8()),
            still.seconds.map(|seconds| (seconds * 1000.) as u32),
        ))
    }

    /// What the sound files `film` has, and those its soundtrack plays, hold,
    /// by their names.
    pub(super) async fn sounds(
        &self,
        film: &Film,
        cx: &mut AsyncApp,
    ) -> Result<HashMap<String, Recorded>, String> {
        self.load(film, cx).await?;
        let files: BTreeSet<&str> = film
            .soundtrack()
            .map(|(sound, _)| sound.file.as_str())
            .chain(film.sound_files().map(|file| file.name.as_str()))
            .collect();
        let asked: Vec<_> = files
            .iter()
            .map(|file| json!({ "src": self.sound(film, file), "file": file }))
            .collect();
        let recorded = self
            .browser
            .read_with(cx, |page, cx| {
                page.eval_async::<Vec<Recorded>>(&format!("film.sounds({})", json!(asked)), MIX, cx)
            })
            .await
            .map_err(|error| error.to_string())?;
        Ok(files.into_iter().map(str::to_owned).zip(recorded).collect())
    }

    /// `film`'s sound from `at` milliseconds: `count` samples, 48,000 a
    /// second, for each side, left before right. Fails where one of its sounds does
    /// not play.
    #[cfg(any(target_os = "macos", windows))]
    pub(super) async fn mix(
        &self,
        film: &Film,
        at: u32,
        count: u32,
        cx: &mut AsyncApp,
    ) -> Result<Vec<i16>, String> {
        self.load(film, cx).await?;
        let text = self
            .browser
            .read_with(cx, |page, cx| {
                page.eval_async::<String>(&format!("film.mix({at}, {count})"), MIX, cx)
            })
            .await
            .map_err(|error| error.to_string())?;
        let bytes = BASE64_STANDARD
            .decode(text)
            .map_err(|error| error.to_string())?;
        let (samples, _) = bytes.as_chunks::<2>();
        Ok(samples
            .iter()
            .map(|&pair| i16::from_le_bytes(pair))
            .collect())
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
    /// `<version>/<shot>/<take>`, or `<version>/media` or `<version>/sounds`.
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
        let safe = |part: &String| {
            !part.is_empty() && part != "." && part != ".." && !part.contains(['/', '\\', '\0'])
        };
        let within = match parts.get(1)?.as_str() {
            media::DIR | sound::DIR => 2,
            _ => 3,
        };
        if parts.len() <= within || !parts.iter().all(safe) {
            return None;
        }
        Some(Self {
            take: parts[..within].join("/"),
            file: parts[1..].iter().collect(),
            name: parts[within..].join("/"),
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

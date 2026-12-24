//! The apps loaded from a folder on this machine: CrabTalk services, each
//! built with `crab` and served by the local node. Which folders are loaded is
//! kept on disk; nothing is built until one is opened.

#[cfg(windows)]
use crate::gateway::link;
use crate::{
    agent::{acp, path},
    config,
    gateway::{
        Gateway,
        node::{Node, Served},
    },
};
use anyhow::{Context as _, Result, bail};
use artifact::{fs, project::Watching};
use notify::{RecursiveMode, Watcher as _};
use protocol::app::{App, Build, Local};
use serde::{Deserialize, Serialize};
use std::{
    collections::{HashMap, hash_map::DefaultHasher},
    hash::{Hash as _, Hasher as _},
    io::ErrorKind,
    path::{Path, PathBuf},
    process::Stdio,
    sync::{Arc, MutexGuard, PoisonError},
    time::Duration,
};
use tokio::{
    process::Command,
    sync::mpsc::{UnboundedReceiver, unbounded_channel},
};

/// Under the data directory.
const FILE: &str = "local-apps.json";
/// What the server name of a loaded app starts with. No server in `mcp.toml`
/// has a colon in its name.
const PREFIX: &str = "local:";
/// What makes a folder an app's.
const PROJECT: &str = "crab.toml";
const PROGRAM: &str = "crab";
/// `crab`'s built-in context, the local node.
const CONTEXT: &str = "node";
/// The first `crab` whose local node serves pages.
const OLDEST: [u32; 3] = [0, 2, 4];
const INSTALL: &str = match cfg!(windows) {
    true => "irm https://crabtalk.ai/install.ps1 | iex",
    false => "curl -fsSL https://crabtalk.ai/install.sh | sh",
};

/// How long after a file is saved the app is built again.
const BOUNCE: Duration = Duration::from_millis(300);
/// Directories nothing in is a source.
const SKIPPED: [&str; 2] = ["target", "node_modules"];
/// Files a build writes beside the sources.
const WRITTEN: [&str; 2] = ["Cargo.lock", "crab.d.ts"];
/// What cargo's progress lines start with.
const PROGRESS: [&str; 9] = [
    "Adding",
    "Blocking",
    "Compiling",
    "Downloaded",
    "Downloading",
    "Finished",
    "Locking",
    "Updating",
    "npm notice",
];
/// How many lines of a failed build are kept, from the last.
const ERROR_LINES: usize = 200;

/// What is kept of a loaded app.
#[derive(Clone, Serialize, Deserialize)]
struct Folder {
    /// The service's name when it was loaded.
    name: String,
    folder: PathBuf,
}

pub(super) struct Loaded {
    kept: Folder,
    build: Build,
    /// Moved by each run of saves.
    edits: u64,
    /// What the last build came to, and the edits it was made at.
    last: Option<(u64, Result<Served, String>)>,
    /// Held by the build under way.
    turn: Arc<tokio::sync::Mutex<()>>,
    /// On from the first build.
    watch: Option<Watching>,
}

impl From<Folder> for Loaded {
    fn from(kept: Folder) -> Self {
        Self {
            kept,
            build: Build::Waiting,
            edits: 0,
            last: None,
            turn: Arc::default(),
            watch: None,
        }
    }
}

impl Loaded {
    fn path() -> Result<PathBuf> {
        Ok(config::data_dir()?.join(FILE))
    }

    pub(super) fn read() -> Vec<Self> {
        Self::path()
            .ok()
            .and_then(|path| std::fs::read(path).ok())
            .and_then(|body| serde_json::from_slice::<Vec<Folder>>(&body).ok())
            .unwrap_or_default()
            .into_iter()
            .map(Self::from)
            .collect()
    }

    fn save(held: &[Self]) -> Result<()> {
        let kept: Vec<_> = held.iter().map(|app| &app.kept).collect();
        fs::save(&Self::path()?, serde_json::to_vec_pretty(&kept)?)?;
        Ok(())
    }

    fn server(&self) -> String {
        format!("{PREFIX}{}", self.kept.name)
    }

    fn app(&self) -> App {
        App {
            server: self.server(),
            tool: String::new(),
            title: self.kept.name.clone(),
            local: Some(Local {
                folder: self.kept.folder.clone(),
                build: self.build.clone(),
            }),
        }
    }
}

/// The parts of a `crab.toml` read here.
#[derive(Default, Deserialize)]
#[serde(default)]
struct Project {
    image: Option<Image>,
    ui: Pages,
}

#[derive(Deserialize)]
struct Image {
    /// `account/service`, a `:version` after it where one is pinned.
    name: String,
}

#[derive(Deserialize)]
#[serde(default)]
struct Pages {
    dir: PathBuf,
    /// In `dir`.
    dist: PathBuf,
}

impl Default for Pages {
    fn default() -> Self {
        Self {
            dir: "ui".into(),
            dist: "dist".into(),
        }
    }
}

impl Project {
    fn read(folder: &Path) -> Result<Self> {
        let path = folder.join(PROJECT);
        let text = match std::fs::read_to_string(&path) {
            Err(why) if why.kind() == ErrorKind::NotFound => bail!(
                "{} holds no {PROJECT}. An app is a CrabTalk service; `crab new` makes one.",
                folder.display()
            ),
            read => read.with_context(|| format!("{} cannot be read", path.display()))?,
        };
        toml::from_str(&text).with_context(|| format!("{} does not read", path.display()))
    }

    /// What the service in `folder` deploys as: its image's name, or its
    /// package's.
    fn service(&self, folder: &Path) -> Result<String> {
        if let Some(image) = &self.image {
            let name = image.name.rsplit('/').next().unwrap_or_default();
            return Ok(name.split(':').next().unwrap_or_default().to_owned());
        }
        let path = folder.join("Cargo.toml");
        let manifest: toml::Table = std::fs::read_to_string(&path)
            .with_context(|| format!("{} cannot be read", path.display()))?
            .parse()
            .with_context(|| format!("{} does not read", path.display()))?;
        manifest
            .get("package")
            .and_then(|package| package.get("name")?.as_str())
            .map(str::to_owned)
            .with_context(|| format!("{} names no package", path.display()))
    }
}

/// Which files of a folder an app is built from.
struct Sources {
    folder: PathBuf,
    /// Where the pages are built to. `None` where they are written by hand.
    dist: Option<PathBuf>,
}

impl Sources {
    fn of(folder: &Path) -> Self {
        let Pages { dir, dist } = Project::read(folder).unwrap_or_default().ui;
        let dir = folder.join(dir);
        Self {
            folder: folder.to_owned(),
            dist: (dist != Path::new(".")).then(|| dir.join(dist)),
        }
    }

    fn holds(&self, path: &Path) -> bool {
        let Ok(rest) = path.strip_prefix(&self.folder) else {
            return false;
        };
        let skipped = rest
            .iter()
            .filter_map(|part| part.to_str())
            .any(|part| part.starts_with('.') || SKIPPED.contains(&part));
        let written = path
            .file_name()
            .and_then(|name| name.to_str())
            .is_some_and(|name| WRITTEN.contains(&name));
        let built = self
            .dist
            .as_ref()
            .is_some_and(|dist| path.starts_with(dist));
        !skipped && !written && !built && !fs::is_temporary(path)
    }

    /// Watch them, `server` built again as they change.
    fn watch(self, server: String) -> Option<Watching> {
        let (sender, changed) = unbounded_channel();
        let folder = self.folder.clone();
        let mut watcher = notify::recommended_watcher(move |event: notify::Result<_>| {
            let Ok(notify::Event { kind, paths, .. }) = event else {
                return;
            };
            if kind.is_access() {
                return;
            }
            for path in paths.into_iter().filter(|path| self.holds(path)) {
                let _ = sender.send(path);
            }
        })
        .ok()?;
        watcher.watch(&folder, RecursiveMode::Recursive).ok()?;
        acp::runtime().spawn(follow(server, changed));
        Some(Watching::new(true, watcher))
    }
}

/// Build `server` again after each run of changes that leaves a file reading
/// otherwise than it last did. A file gone that was not seen before counts for
/// none: build tools make and delete their own.
async fn follow(server: String, mut changed: UnboundedReceiver<PathBuf>) {
    let mut seen: HashMap<PathBuf, Option<u64>> = HashMap::new();
    while let Some(first) = changed.recv().await {
        tokio::time::sleep(BOUNCE).await;
        let mut paths = vec![first];
        while let Ok(path) = changed.try_recv() {
            paths.push(path);
        }
        paths.sort();
        paths.dedup();
        let mut edited = false;
        for path in paths {
            if path.is_dir() {
                continue;
            }
            let now = std::fs::read(&path).ok().map(|body| {
                let mut hasher = DefaultHasher::new();
                body.hash(&mut hasher);
                hasher.finish()
            });
            edited |= seen.insert(path, now).flatten() != now;
        }
        if edited {
            Gateway::get().edited(&server);
        }
    }
}

/// Run `crab` with `args`, and answer what it printed, or what it said of why
/// it failed.
async fn crab(args: &[&str]) -> Result<String, String> {
    let mut command = Command::new(path::program(PROGRAM));
    command.args(args).stdin(Stdio::null()).kill_on_drop(true);
    #[cfg(windows)]
    command.creation_flags(link::CREATE_NO_WINDOW);
    let output = match command.output().await {
        Err(why) if why.kind() == ErrorKind::NotFound => {
            return Err(format!(
                "Building an app takes crab, which is not on this machine's PATH. Install it with\n\n{INSTALL}"
            ));
        }
        ran => ran.map_err(|why| format!("crab did not start: {why}"))?,
    };
    if output.status.success() {
        return Ok(String::from_utf8_lossy(&output.stdout).into_owned());
    }
    let said = String::from_utf8_lossy(&output.stderr);
    let lines: Vec<_> = said
        .lines()
        .filter(|line| {
            let line = line.trim_start();
            !PROGRESS.iter().any(|progress| line.starts_with(progress))
        })
        .collect();
    let said = lines[lines.len().saturating_sub(ERROR_LINES)..].join("\n");
    Err(match said.trim() {
        "" => format!("crab stopped with {}", output.status),
        said => said.to_owned(),
    })
}

/// Build the service in `folder` and have the local node serve it, starting
/// the node where it is not running.
async fn deploy(folder: &Path) -> Result<Served, String> {
    let printed = crab(&["--version"]).await?;
    let version = printed.split_whitespace().nth(1).unwrap_or_default();
    let mut numbers = version
        .split(['.', '-'])
        .map(|part| part.parse().unwrap_or(0));
    let found: [u32; 3] = std::array::from_fn(|_| numbers.next().unwrap_or(0));
    if found < OLDEST {
        let [major, minor, patch] = OLDEST;
        return Err(format!(
            "Building an app takes crab {major}.{minor}.{patch} or newer, and this machine has {version}. Update it with\n\ncrab update"
        ));
    }
    let service = Project::read(folder)
        .and_then(|project| project.service(folder))
        .map_err(|why| format!("{why:#}"))?;
    let at = folder
        .to_str()
        .ok_or_else(|| format!("{} is not a UTF-8 path", folder.display()))?;
    crab(&["--context", CONTEXT, "deploy", at]).await?;

    #[derive(Deserialize)]
    struct Context {
        name: String,
        host: String,
    }
    let contexts: Vec<Context> = serde_json::from_str(&crab(&["--json", "context", "ls"]).await?)
        .map_err(|why| format!("crab's contexts do not read: {why}"))?;
    let host = contexts
        .into_iter()
        .find(|context| context.name == CONTEXT)
        .map(|context| context.host)
        .ok_or("crab names no local node")?;
    Served::find(&host, service).await
}

impl Gateway {
    fn loaded(&self) -> MutexGuard<'_, Vec<Loaded>> {
        self.loaded.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// `change` made to the loaded app `server`, where there is one.
    fn with_loaded<T>(&self, server: &str, change: impl FnOnce(&mut Loaded) -> T) -> Option<T> {
        self.loaded()
            .iter_mut()
            .find(|app| app.server() == server)
            .map(change)
    }

    pub(super) fn is_loaded(server: &str) -> bool {
        server.starts_with(PREFIX)
    }

    pub(super) fn loaded_apps(&self) -> Vec<App> {
        self.loaded().iter().map(Loaded::app).collect()
    }

    /// List the app in `folder`, and answer the server it is asked by.
    pub(crate) fn load(&self, folder: &Path) -> Result<String> {
        let folder = std::fs::canonicalize(folder)
            .with_context(|| format!("{} cannot be read", folder.display()))?;
        let name = Project::read(&folder)?.service(&folder)?;
        let mut loaded = self.loaded();
        if let Some(held) = loaded.iter().find(|app| app.kept.folder == folder) {
            return Ok(held.server());
        }
        if let Some(held) = loaded.iter().find(|app| app.kept.name == name) {
            bail!(
                "{name} is already loaded from {}",
                held.kept.folder.display()
            );
        }
        let app = Loaded::from(Folder { name, folder });
        let server = app.server();
        loaded.push(app);
        Loaded::save(&loaded)?;
        drop(loaded);
        self.relisted();
        Ok(server)
    }

    pub(crate) fn unload(&self, server: &str) -> Result<()> {
        let mut loaded = self.loaded();
        loaded.retain(|app| app.server() != server);
        Loaded::save(&loaded)?;
        drop(loaded);
        self.close(|key| key.name == server);
        self.relisted();
        Ok(())
    }

    /// The loaded app `server` as the node serves it, built where it was not
    /// since a file was last saved, or where its last build failed and
    /// `retry` is set. One build of it runs at a time.
    pub(super) async fn built(&self, server: &str, retry: bool) -> Result<Served, String> {
        let gone = || "The app is no longer loaded".to_owned();
        let turn = self
            .with_loaded(server, |app| app.turn.clone())
            .ok_or_else(gone)?;
        let _turn = turn.lock().await;
        let mut retry = retry;
        loop {
            let (folder, edits, last) = self
                .with_loaded(server, |app| {
                    (app.kept.folder.clone(), app.edits, app.last.clone())
                })
                .ok_or_else(gone)?;
            if let Some((at, outcome)) = last
                && at == edits
                && !(retry && outcome.is_err())
            {
                return outcome;
            }
            retry = false;
            self.with_loaded(server, |app| {
                app.build = Build::Building;
                if app.watch.is_none() {
                    app.watch = Sources::of(&folder).watch(server.to_owned());
                }
            });
            self.relisted();
            let outcome = deploy(&folder).await;
            let settled = self
                .with_loaded(server, |app| {
                    app.last = Some((edits, outcome.clone()));
                    let settled = app.edits == edits;
                    if settled {
                        app.build = match &outcome {
                            Ok(served) => Build::Ready(served.digest.clone()),
                            Err(why) => Build::Failed(why.clone()),
                        };
                    }
                    settled
                })
                .ok_or_else(gone)?;
            if settled {
                self.relisted();
                return outcome;
            }
        }
    }

    /// The loaded app `server` for the user to open, served again where the
    /// node no longer has what was last built.
    pub(super) async fn reach(&self, server: &str) -> Result<Served, String> {
        let served = self.built(server, true).await?;
        if Node::new(served.clone()).is_served().await {
            return Ok(served);
        }
        self.with_loaded(server, |app| app.last = None);
        self.built(server, false).await
    }

    /// A file of the loaded app `server` was saved.
    fn edited(&'static self, server: &str) {
        self.with_loaded(server, |app| app.edits += 1);
        let server = server.to_owned();
        acp::runtime().spawn(async move { self.built(&server, false).await });
    }
}

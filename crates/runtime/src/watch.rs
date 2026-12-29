//! The watches on the open projects' `.cydonia/`. What changes there, gathered
//! for a bounce after the first change, waits for [`Runtime::poll`], which
//! reads the articles, boards, canvases, designs and films it names again and lists
//! the paths as [`Event::Changed`]; [`Runtime::waker`] is notified when it
//! arrives.

use crate::Runtime;
use artifact::project::{Project as _, Watching, fs, fs::Touched};
use protocol::{articles, boards, canvases, designs, films, project::Event};
use std::{
    collections::{BTreeSet, HashMap},
    path::{Path, PathBuf},
    sync::{
        Arc,
        atomic::{AtomicU64, Ordering},
        mpsc::{self, Receiver, Sender},
    },
    time::Duration,
};
use tokio::sync::{
    Notify,
    mpsc::{UnboundedReceiver, UnboundedSender, unbounded_channel},
};

/// How long after a change in a watched directory it is read again, in
/// milliseconds, where `settings.toml` does not say.
pub const BOUNCE: u64 = 150;
/// What the bounce is clamped to.
pub const BOUNCE_RANGE: (u64, u64) = (20, 2_000);

/// The bounce of `ms` milliseconds, clamped to [`BOUNCE_RANGE`].
pub fn bounce(ms: u64) -> Duration {
    Duration::from_millis(ms.clamp(BOUNCE_RANGE.0, BOUNCE_RANGE.1))
}

/// The watch on each open project's `.cydonia/`, by the project's path as it
/// was opened, and the paths they saw change, gathered on the bounce thread.
pub(crate) struct Watches {
    held: HashMap<PathBuf, Watching>,
    knocks: Sender<(PathBuf, Vec<PathBuf>)>,
    quiet: UnboundedReceiver<(PathBuf, Vec<PathBuf>)>,
    /// The bounce, in milliseconds.
    bounce: Arc<AtomicU64>,
}

impl Watches {
    pub(crate) fn start(bounce_ms: u64, wake: Arc<Notify>) -> Self {
        let (knocks, knocked) = mpsc::channel();
        let (quieted, quiet) = unbounded_channel();
        let bounce = Arc::new(AtomicU64::new(bounce_ms));
        let held = bounce.clone();
        std::thread::Builder::new()
            .name("cydonia-watch".to_owned())
            .spawn(move || gather(&knocked, &quieted, &held, &wake))
            .unwrap_or_else(|error| panic!("failed to start cydonia-watch: {error}"));
        Self {
            held: HashMap::new(),
            knocks,
            quiet,
            bounce,
        }
    }

    /// Watch the `.cydonia/` of `store`, the project opened at `path`.
    pub(crate) fn watch(&mut self, path: PathBuf, store: &fs::Project) {
        let (knocks, root) = (self.knocks.clone(), path.clone());
        let watching = store.watch(move |paths| {
            let _ = knocks.send((root.clone(), paths));
        });
        match watching {
            Some(watching) => self.held.insert(path, watching),
            None => self.held.remove(&path),
        };
    }

    pub(crate) fn unwatch(&mut self, path: &Path) {
        self.held.remove(path);
    }
}

/// On the bounce thread: each run of knocks, a bounce after its first, handed
/// on per project.
fn gather(
    knocked: &Receiver<(PathBuf, Vec<PathBuf>)>,
    quieted: &UnboundedSender<(PathBuf, Vec<PathBuf>)>,
    bounce_ms: &AtomicU64,
    wake: &Notify,
) {
    while let Ok(first) = knocked.recv() {
        std::thread::sleep(bounce(bounce_ms.load(Ordering::Relaxed)));
        let mut run: Vec<(PathBuf, Vec<PathBuf>)> = vec![first];
        for (root, paths) in knocked.try_iter() {
            match run.iter_mut().find(|(at, _)| *at == root) {
                Some((_, held)) => held.extend(paths),
                None => run.push((root, paths)),
            }
        }
        for knock in run {
            if quieted.send(knock).is_err() {
                return;
            }
        }
        wake.notify_one();
    }
}

impl Runtime {
    /// Read a watched directory again `ms` milliseconds, clamped, after a
    /// change.
    pub fn set_watch_bounce(&self, ms: u64) {
        self.watches.bounce.store(ms, Ordering::Relaxed);
    }

    /// Read again what the watches saw change in each open project, and list
    /// the paths for whoever reads the rest.
    pub(crate) fn take_watches(&mut self) {
        while let Ok((root, paths)) = self.watches.quiet.try_recv() {
            let Some(ix) = self.open_ix(&root) else {
                continue;
            };
            let (path, store) = (
                self.projects[ix].project.path.clone(),
                self.projects[ix].store.clone(),
            );
            if self
                .watches
                .held
                .get(&path)
                .is_some_and(|watching| !watching.settled)
            {
                self.watches.watch(path.clone(), &store);
            }
            self.reread(&path, &paths);
            let own = artifact::project::Root::new(path.clone()).cydonia();
            let changed: Vec<PathBuf> = paths.iter().map(|changed| own.join(changed)).collect();
            self.rehash(&changed);
            self.emit_project(Event::Changed {
                project: path,
                paths,
            });
        }
    }

    /// Read again the articles, boards, canvases, designs and films `paths` name in
    /// the project at `path`. An empty path names everything.
    fn reread(&mut self, path: &Path, paths: &[PathBuf]) {
        let (mut articles, mut canvases, mut designs) = (false, false, false);
        let (mut films, mut every) = (false, false);
        let mut boards: Option<Option<BTreeSet<String>>> = None;
        for touched in paths.iter().map(|path| Touched::of(path)) {
            match touched {
                Touched::Canvases => canvases = true,
                Touched::Designs => designs = true,
                Touched::Films => films = true,
                Touched::Boards => boards = Some(None),
                Touched::Board(id) => match &mut boards {
                    Some(Some(ids)) => {
                        ids.insert(id);
                    }
                    Some(None) => {}
                    None => boards = Some(Some(BTreeSet::from([id]))),
                },
                Touched::Everything => every = true,
                Touched::Articles => articles = true,
                Touched::Data => {}
            }
        }
        if every {
            (articles, canvases, designs, films) = (true, true, true, true);
            boards = Some(None);
        }
        if articles {
            let mut held = self.articles();
            articles::Handler::reload(&mut *held, path.to_path_buf());
            held.reread_open(path);
        }
        if let Some(ids) = boards {
            let ids = ids.map(|ids| ids.into_iter().collect());
            boards::Handler::reload(&mut *self.boards(), path.to_path_buf(), ids);
        }
        if canvases {
            canvases::Handler::reload(&mut *self.canvases(), path.to_path_buf());
        }
        if designs {
            let mut held = self.designs();
            let shown = held.shown(path);
            let paths = (!every).then(|| paths.to_vec());
            designs::Handler::reload(&mut *held, path.to_path_buf(), paths, shown);
        }
        if films {
            let mut held = self.films();
            let shown = held.shown(path);
            let paths = (!every).then(|| paths.to_vec());
            films::Handler::reload(&mut *held, path.to_path_buf(), paths, shown);
        }
    }
}

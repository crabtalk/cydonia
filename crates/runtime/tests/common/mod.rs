//! A scratch project held open by this process's runtime, and the MCP tools
//! answered by it, torn down when the test ends.

// Every test binary compiles this module whole and reaches for a part of it, so
// what one of them leaves alone is not dead.
#![allow(dead_code)]

use artifact::project::{self, Project as _};
use cydonia_runtime::Runtime;
use mcp::{
    Server,
    tool::{Answer, Outcome, Trouble},
    tools,
};
use protocol::projects::Handler as _;
use serde_json::Value;
use std::{
    fs,
    ops::Deref,
    path::{Path, PathBuf},
    sync::{Arc, Mutex, MutexGuard, PoisonError, atomic::AtomicBool},
};

/// The process's runtime, made on first use with its config directory under
/// the system's temporary directory and the tools answered from it.
static RUNTIME: Mutex<Option<Runtime>> = Mutex::new(None);

fn runtime() -> MutexGuard<'static, Option<Runtime>> {
    let mut held = RUNTIME.lock().unwrap_or_else(PoisonError::into_inner);
    if held.is_none() {
        let config = std::env::temp_dir().join(format!("cydonia-runtime-{}", std::process::id()));
        fs::create_dir_all(&config).unwrap();
        // Before the runtime starts a thread; nextest gives each test its own
        // process.
        unsafe { std::env::set_var("XDG_CONFIG_HOME", &config) };
        let mut runtime = Runtime::load();
        runtime.serve_tools();
        *held = Some(runtime);
    }
    held
}

/// Hold the project at `path` open, its boards read off disk now.
pub fn open(path: &Path) {
    let mut held = runtime();
    let runtime = held.as_mut().expect("made above");
    runtime.close_project(path.to_path_buf());
    runtime.open_project(path.to_path_buf());
    runtime.take();
}

/// `f` on the process's runtime.
pub fn with<T>(f: impl FnOnce(&mut Runtime) -> T) -> T {
    let mut held = runtime();
    f(held.as_mut().expect("made above"))
}

/// Block until every write the runtime was asked for is on disk.
pub fn settle() {
    let mut held = runtime();
    let runtime = held.as_mut().expect("made above");
    runtime.settle_writes();
    runtime.take();
}

pub struct Scratch(PathBuf);

impl Scratch {
    pub fn new(name: &str) -> Self {
        let dir = std::env::temp_dir().join(format!(
            "cydonia-runtime-tools-{name}-{}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        Self(dir)
    }

    pub fn path(&self) -> &Path {
        &self.0
    }

    /// The store under it, once every write asked for is on disk.
    pub fn store(&self) -> project::fs::Project {
        settle();
        project::fs::Project::new(&self.0)
    }

    /// Put a board in it through the store, as another writer would.
    pub fn store_create(&self, name: &str, key: &str) -> Option<artifact::board::Board> {
        self.store()
            .create_board(name, key, artifact::board::View::Lanes)
            .ok()
    }

    /// Every tool set, with the scratch project held open and its boards read
    /// again off disk.
    pub fn server(&self) -> Served {
        open(self.path());
        Served(
            Server::new()
                .mount(&tools::article::TOOLS)
                .mount(&tools::canvas::TOOLS)
                .mount(&tools::design::TOOLS)
                .mount(&tools::board::TOOLS)
                .mount(&tools::table::TOOLS)
                .mount(&tools::project::TOOLS)
                .mount(&tools::session::TOOLS)
                .mount(&tools::workspace::TOOLS)
                .deletes(Arc::new(AtomicBool::new(true))),
        )
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

/// A server whose calls are on disk once they answer.
pub struct Served(Server);

impl Deref for Served {
    type Target = Server;

    fn deref(&self) -> &Server {
        &self.0
    }
}

impl Served {
    pub fn call(&self, name: &str, arguments: Value, at: Option<&Path>) -> Outcome {
        let outcome = self.0.call(name, arguments, at);
        settle();
        outcome
    }

    pub fn call_from(
        &self,
        name: &str,
        arguments: Value,
        at: Option<&Path>,
        session: Option<&str>,
    ) -> Outcome {
        let outcome = self.0.call_from(name, arguments, at, session);
        settle();
        outcome
    }

    pub fn writable(self, switch: Arc<AtomicBool>) -> Self {
        Self(self.0.writable(switch))
    }

    pub fn deletes(self, switch: Arc<AtomicBool>) -> Self {
        Self(self.0.deletes(switch))
    }
}

/// The projects the runtime holds, as the tools reach them.
pub struct Rail;

impl Rail {
    /// Hold each of `open` open, beside whatever else is.
    pub fn holding(open: &[&Path]) -> Self {
        for path in open {
            self::open(path);
        }
        Self
    }

    /// Hold one more project open.
    pub fn also(path: &Path) {
        open(path);
    }
}

/// What a call that worked said.
pub fn said(outcome: Outcome) -> String {
    match outcome {
        Ok(answer) => answer.text,
        Err(Trouble::Refused(why)) => panic!("refused: {why}"),
        Err(Trouble::Invalid(why)) => panic!("invalid: {why}"),
    }
}

/// What a call that was told no said.
pub fn refused(outcome: Outcome) -> String {
    match outcome {
        Err(Trouble::Refused(why)) => why,
        Err(Trouble::Invalid(why)) => panic!("invalid, not refused: {why}"),
        Ok(answer) => panic!("it worked: {}", answer.text),
    }
}

/// What a call answered beside its words.
pub fn structured(outcome: Outcome) -> Value {
    match outcome {
        Ok(Answer { data, .. }) => data.expect("the call answered with data"),
        Err(Trouble::Refused(why)) => panic!("refused: {why}"),
        Err(Trouble::Invalid(why)) => panic!("invalid: {why}"),
    }
}

pub fn invalid(outcome: Outcome) -> String {
    match outcome {
        Err(Trouble::Invalid(why)) => why,
        Err(Trouble::Refused(why)) => panic!("refused, not invalid: {why}"),
        Ok(answer) => panic!("it worked: {}", answer.text),
    }
}

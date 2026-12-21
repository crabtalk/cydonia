//! What names a project inside the app: an id per directory on a machine,
//! handed out the first time a path to it is seen and kept for the life of
//! the process.
//!
//! A path becomes an id where it comes in — a file read, a tool, the picker —
//! and an id becomes a path where one goes out: a file written, a process
//! spawned.

use cupola::client::host::HostId;
use std::{
    collections::{BTreeMap, HashMap},
    path::{Path, PathBuf},
};

/// The machine a project or a session is on: the one the window runs on,
/// whose runtime it embeds, or a saved one it connects to.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Machine {
    Local,
    Saved(HostId),
}

impl Machine {
    /// `path` resolved on this machine's filesystem where it is on this
    /// machine, and as given on a saved one.
    pub fn settle(self, path: &Path) -> PathBuf {
        match self {
            Self::Local => path.canonicalize().unwrap_or_else(|_| path.to_path_buf()),
            Self::Saved(_) => path.to_path_buf(),
        }
    }
}

/// A project, whether it is open or not. Two paths that resolve to one
/// directory on this machine are one id; one path on two machines is two.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct ProjectId(u32);

impl std::fmt::Display for ProjectId {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}", self.0)
    }
}

/// Every project path seen, and the id each was given.
#[derive(Default)]
pub struct ProjectIds {
    /// By id: the machine and the path it was first seen under.
    seen: Vec<(Machine, PathBuf)>,
    /// Every path seen, as given and, on this machine, as the filesystem
    /// resolves it.
    ids: HashMap<(Machine, PathBuf), ProjectId>,
}

impl ProjectIds {
    /// The id of the project at `path` on `machine`, given one where it has
    /// none.
    ///
    /// Resolves a path on this machine on the filesystem the first time it
    /// is seen, and never again.
    pub fn intern(&mut self, machine: Machine, path: &Path) -> ProjectId {
        let given = (machine, path.to_path_buf());
        if let Some(id) = self.ids.get(&given) {
            return *id;
        }
        let settled = machine.settle(path);
        let id = match self.ids.get(&(machine, settled.clone())) {
            Some(id) => *id,
            None => {
                let id = ProjectId(self.seen.len() as u32);
                self.seen.push(given.clone());
                self.ids.insert((machine, settled), id);
                id
            }
        };
        self.ids.insert(given, id);
        id
    }

    /// The id of `path` on `machine`, where it has been seen as given or as
    /// it resolves. Makes no filesystem call.
    pub fn find(&self, machine: Machine, path: &Path) -> Option<ProjectId> {
        self.ids.get(&(machine, path.to_path_buf())).copied()
    }

    /// The path `id` was first seen under, on its machine.
    pub fn path(&self, id: ProjectId) -> &Path {
        &self.seen[id.0 as usize].1
    }

    /// The machine `id` is on.
    pub fn machine(&self, id: ProjectId) -> Machine {
        self.seen[id.0 as usize].0
    }

    /// The path `id` is kept under on the desktop: its path, where it is on
    /// this machine. Nothing of another machine's is kept.
    pub fn kept(&self, id: ProjectId) -> Option<&Path> {
        (self.machine(id) == Machine::Local).then(|| self.path(id))
    }

    /// `held`, read from the desktop: keyed by the id of each path on this
    /// machine. Two paths to one project are one key, the later's value kept.
    pub fn intern_keys<V>(&mut self, held: BTreeMap<PathBuf, V>) -> BTreeMap<ProjectId, V> {
        held.into_iter()
            .map(|(path, value)| (self.intern(Machine::Local, &path), value))
            .collect()
    }

    /// `held`, keyed by path as the desktop keeps it: see [`Self::kept`].
    pub fn path_keys<V: Clone>(&self, held: &BTreeMap<ProjectId, V>) -> BTreeMap<PathBuf, V> {
        held.iter()
            .filter_map(|(id, value)| Some((self.kept(*id)?.to_path_buf(), value.clone())))
            .collect()
    }
}

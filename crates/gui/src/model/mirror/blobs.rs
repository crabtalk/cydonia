//! The blobs a machine's files are fetched into, one file per content hash,
//! and the size they are held to: past the cap, the least recently used one
//! nothing pins is removed first.

use cupola::client::host::HostId;
use std::{
    collections::{HashMap, HashSet},
    io,
    path::{Path, PathBuf},
    time::SystemTime,
};

/// Where a machine's blobs are, under its directory.
const BLOBS: &str = "blobs";
/// Where a machine's files are linked, at the path each has on the machine.
const FILES: &str = "files";
/// What a blob being fetched is called until its bytes are checked.
const PART: &str = "part";

/// Every machine's blobs, under one directory: `<machine>/blobs/<hash>`.
/// Nothing is read off disk before the first blob is asked about.
pub struct Blobs {
    dir: PathBuf,
    /// How many bytes the blobs are held to.
    cap: u64,
    /// Whether the blobs on disk were read.
    loaded: bool,
    /// Each blob's size and when it was last linked, or fetched.
    held: HashMap<(HostId, String), (u64, SystemTime)>,
    total: u64,
}

impl Blobs {
    /// The blobs under `dir`, held to `cap` bytes.
    pub fn new(dir: PathBuf, cap: u64) -> Self {
        Self {
            dir,
            cap,
            loaded: false,
            held: HashMap::new(),
            total: 0,
        }
    }

    /// Read the blobs off disk, once. Blobs fetched only in part, and every
    /// machine's links, are removed.
    fn load(&mut self) {
        if std::mem::replace(&mut self.loaded, true) {
            return;
        }
        let blobs = self;
        let Ok(machines) = std::fs::read_dir(&blobs.dir) else {
            return;
        };
        for machine in machines.flatten() {
            let Some(id) = machine
                .file_name()
                .to_str()
                .and_then(|name| name.parse::<HostId>().ok())
            else {
                continue;
            };
            let _ = std::fs::remove_dir_all(machine.path().join(FILES));
            let Ok(entries) = std::fs::read_dir(machine.path().join(BLOBS)) else {
                continue;
            };
            for entry in entries.flatten() {
                let path = entry.path();
                if path.extension().is_some_and(|extension| extension == PART) {
                    let _ = std::fs::remove_file(&path);
                    continue;
                }
                let (Some(hash), Ok(meta)) = (
                    path.file_name().and_then(|name| name.to_str()),
                    entry.metadata(),
                ) else {
                    continue;
                };
                let used = meta.modified().unwrap_or(SystemTime::UNIX_EPOCH);
                blobs.total += meta.len();
                blobs.held.insert((id, hash.to_owned()), (meta.len(), used));
            }
        }
    }

    /// Machine `id`'s directory.
    pub fn machine(&self, id: HostId) -> PathBuf {
        self.dir.join(id.to_string())
    }

    /// Where machine `id`'s files are linked.
    pub fn files(&self, id: HostId) -> PathBuf {
        self.machine(id).join(FILES)
    }

    /// The directory every machine's blobs are under.
    pub fn dir(&self) -> &Path {
        &self.dir
    }

    /// The blob of `hash` from machine `id`, whether it is held or not.
    pub fn path(&self, id: HostId, hash: &str) -> PathBuf {
        self.machine(id).join(BLOBS).join(hash)
    }

    /// Where the blob of `hash` is written while it is fetched.
    pub fn part(&self, id: HostId, hash: &str) -> PathBuf {
        self.path(id, hash).with_extension(PART)
    }

    pub fn has(&mut self, id: HostId, hash: &str) -> bool {
        self.load();
        self.held.contains_key(&(id, hash.to_owned()))
    }

    /// Hold the blob written at [`Self::path`], then remove the least
    /// recently used ones not in `pinned` until the blobs fit the cap.
    pub fn add(&mut self, id: HostId, hash: &str, pinned: &HashSet<(HostId, String)>) {
        self.load();
        let Ok(meta) = std::fs::metadata(self.path(id, hash)) else {
            return;
        };
        let key = (id, hash.to_owned());
        if let Some((size, _)) = self.held.insert(key, (meta.len(), SystemTime::now())) {
            self.total -= size;
        }
        self.total += meta.len();
        while self.total > self.cap {
            let Some(oldest) = self
                .held
                .iter()
                .filter(|(key, _)| !pinned.contains(*key))
                .min_by_key(|(_, (_, used))| *used)
                .map(|(key, _)| key.clone())
            else {
                return;
            };
            let _ = std::fs::remove_file(self.path(oldest.0, &oldest.1));
            if let Some((size, _)) = self.held.remove(&oldest) {
                self.total -= size;
            }
        }
    }

    /// Link the blob of `hash` from machine `id` at `to`, in place of what is
    /// there, and count it as used now.
    pub fn link(&mut self, id: HostId, hash: &str, to: &Path) -> io::Result<()> {
        self.load();
        let blob = self.path(id, hash);
        let (Some(dir), Some(name)) = (to.parent(), to.file_name()) else {
            return Err(io::Error::other("no file name"));
        };
        std::fs::create_dir_all(dir)?;
        let mut linking = name.to_owned();
        linking.push(".link");
        let linking = dir.join(linking);
        let _ = std::fs::remove_file(&linking);
        std::fs::hard_link(&blob, &linking)?;
        std::fs::rename(&linking, to)?;
        // Over a link to the same blob, the rename leaves both in place.
        let _ = std::fs::remove_file(&linking);
        if let Some((_, used)) = self.held.get_mut(&(id, hash.to_owned())) {
            *used = SystemTime::now();
        }
        Ok(())
    }

    /// Remove machine `id`'s blobs and links.
    pub fn remove(&mut self, id: HostId) {
        self.load();
        let _ = std::fs::remove_dir_all(self.machine(id));
        let total = &mut self.total;
        self.held.retain(|(held, _), (size, _)| {
            let keep = *held != id;
            if !keep {
                *total -= *size;
            }
            keep
        });
    }
}

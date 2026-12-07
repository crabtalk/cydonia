//! The project a first run opens on: two articles and a board, written into a
//! directory of cydonia's own.
//!
//! The content lives at `crates/runtime/assets/welcome/.cydonia/` and is a
//! project in its own right: open that directory in the app to edit it. It is
//! embedded in the binary.

use crate::config;
use artifact::{article, project::fs};
use std::{
    io::{self, Write as _},
    path::{Path, PathBuf},
    time::{Duration, SystemTime},
};

/// A file's path under `assets/welcome/.cydonia`, and its bytes.
type File = (&'static str, &'static [u8]);

macro_rules! file {
    ($path:literal) => {
        (
            $path,
            include_bytes!(concat!(
                env!("CARGO_MANIFEST_DIR"),
                "/assets/welcome/.cydonia/",
                $path
            )) as &[u8],
        )
    };
}

/// The entries, oldest first, each as the files it is made of.
///
/// Entries are listed newest first, so this is the reading order reversed:
/// `Start here`, then `Writing in Cydonia`, then `Getting started`. The order
/// is written into the mtimes by [`write`]: every file of one seed is created
/// inside the same millisecond, which is the resolution the sort reads.
const SEED: &[&[File]] = &[
    &[
        file!("boards/1789958240578/board.toml"),
        file!("boards/1789958240578/cards/1789958255848/content.md"),
        file!("boards/1789958240578/cards/1789958255848/properties.toml"),
        file!("boards/1789958240578/cards/1789958255848-2/content.md"),
        file!("boards/1789958240578/cards/1789958255848-2/properties.toml"),
        file!("boards/1789958240578/cards/1789958255848-3/content.md"),
        file!("boards/1789958240578/cards/1789958255848-3/properties.toml"),
        file!("boards/1789958240578/cards/1789958255848-4/content.md"),
        file!("boards/1789958240578/cards/1789958255848-4/properties.toml"),
        file!("boards/1789958240578/cards/1789958255848-5/content.md"),
        file!("boards/1789958240578/cards/1789958255848-5/properties.toml"),
        file!("boards/1789958240578/cards/1789958255848-6/content.md"),
        file!("boards/1789958240578/cards/1789958255848-6/properties.toml"),
    ],
    &[
        file!("articles/1789958235652/content.md"),
        file!("articles/1789958235652/properties.toml"),
        file!("articles/1789958235652/cover-833563.svg"),
    ],
    &[
        file!("articles/1789958219063/content.md"),
        file!("articles/1789958219063/properties.toml"),
    ],
];

/// The document of the entry a first run lands on, under `.cydonia/`. It is
/// the newest entry, so it is also the top of the sidebar.
const LANDING: &str = "articles/1789958219063/content.md";

/// A second between entries: far coarser than the millisecond the sort reads,
/// and coarse enough that a filesystem storing whole seconds still orders them.
const APART: Duration = Duration::from_secs(1);

/// Every file of the welcome project, named under `.cydonia/`.
pub fn files() -> impl Iterator<Item = File> {
    SEED.iter().flat_map(|entry| entry.iter().copied())
}

/// `~/.local/share/cydonia/welcome`, beside the agents and the grammars.
pub fn path() -> Option<PathBuf> {
    config::data_dir().ok().map(|dir| dir.join("welcome"))
}

/// The id of the article a welcome project opens on.
pub fn landing() -> String {
    article::id_of(Path::new(LANDING))
}

/// Write the seed under `root`, oldest entry first, with the project's own
/// `.cydonia/` and ignore file.
pub(crate) fn write(root: &Path) -> io::Result<()> {
    let dir = fs::Project::new(root).init()?;
    let span = APART * SEED.len() as u32;
    let base = SystemTime::now()
        .checked_sub(span)
        .unwrap_or(SystemTime::UNIX_EPOCH);
    for (step, entry) in SEED.iter().enumerate() {
        let stamp = base + APART * step as u32;
        for (name, bytes) in *entry {
            let path = dir.join(name);
            if let Some(parent) = path.parent() {
                std::fs::create_dir_all(parent)?;
            }
            let mut file = std::fs::File::create(&path)?;
            file.write_all(bytes)?;
            file.set_modified(stamp)?;
        }
    }
    Ok(())
}

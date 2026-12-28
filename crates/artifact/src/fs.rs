//! Writing a file whole, or a line at its end.

use std::{
    io::{self, Read as _, Seek as _, Write as _},
    path::Path,
    sync::atomic::{AtomicUsize, Ordering},
};

/// What a temporary file of [`save`]'s ends in.
const PART: &str = ".part";

/// The temporary files [`save`] has made in this process.
static NEXT: AtomicUsize = AtomicUsize::new(0);

/// Whether `path` is a temporary file [`save`] writes before renaming it.
pub fn is_temporary(path: &Path) -> bool {
    path.file_name()
        .and_then(|name| name.to_str())
        .is_some_and(|name| name.starts_with('.') && name.ends_with(PART))
}

/// Write `contents` to `path` through a temporary file beside it, renamed over
/// it: a reader sees the old contents or the new, never part of either. The
/// directory is made where it is missing.
pub fn save(path: &Path, contents: impl AsRef<[u8]>) -> io::Result<()> {
    save_checked(path, contents, || Ok(()))
}

/// Add `line` to the end of the file at `path`, made where it is missing, and
/// answer how long the file is. After a line cut short it starts one of its
/// own.
pub fn append_line(path: &Path, line: &str) -> io::Result<u64> {
    let mut file = std::fs::OpenOptions::new()
        .create(true)
        .read(true)
        .append(true)
        .open(path)?;
    let mut added = Vec::with_capacity(line.len() + 2);
    if file.metadata()?.len() > 0 {
        let mut last = [0];
        file.seek(io::SeekFrom::End(-1))?;
        file.read_exact(&mut last)?;
        if last != *b"\n" {
            added.push(b'\n');
        }
    }
    added.extend_from_slice(line.as_bytes());
    added.push(b'\n');
    file.write_all(&added)?;
    file.sync_data()?;
    Ok(file.metadata()?.len())
}

/// [`save`], readable and writable by its owner alone, on Unix from before
/// anything is in it.
pub fn save_private(path: &Path, contents: impl AsRef<[u8]>) -> io::Result<()> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::{OpenOptionsExt as _, PermissionsExt as _};
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir)?;
        }
        std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .mode(0o600)
            .open(path)?
            .set_permissions(std::fs::Permissions::from_mode(0o600))?;
    }
    save(path, contents)
}

/// [`save`], with `check` run after the temporary is written and before the
/// rename; an error from it leaves `path` as it was. A file already at `path`
/// keeps its permissions.
pub fn save_checked(
    path: &Path,
    contents: impl AsRef<[u8]>,
    check: impl FnOnce() -> io::Result<()>,
) -> io::Result<()> {
    let dir = path
        .parent()
        .ok_or_else(|| io::Error::other("a file to save has a directory"))?;
    std::fs::create_dir_all(dir)?;
    let name = path.file_name().unwrap_or_default().to_string_lossy();
    let temporary = dir.join(format!(
        ".{name}.{}-{}{PART}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    ));
    let written = (|| {
        let mut file = std::fs::File::create(&temporary)?;
        if let Ok(metadata) = std::fs::metadata(path) {
            file.set_permissions(metadata.permissions())?;
        }
        file.write_all(contents.as_ref())?;
        file.sync_all()?;
        check()?;
        std::fs::rename(&temporary, path)
    })();
    if written.is_err() {
        let _ = std::fs::remove_file(&temporary);
    }
    written
}

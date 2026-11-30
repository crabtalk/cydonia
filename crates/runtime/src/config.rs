//! Where this machine keeps Cydonia's files, and the TOML they are written in.

use anyhow::Result;
use serde::Serialize;
use std::path::{Path, PathBuf};

/// Where installed agents are put — `$XDG_DATA_HOME/cydonia`, defaulting to
/// `~/.local/share/cydonia`. Programs, not preferences, so they do not belong
/// beside the files a person edits.
pub fn data_dir() -> Result<PathBuf> {
    artifact::backup::data_dir()
}

/// Cydonia's config directory: `$XDG_CONFIG_HOME/cydonia`, defaulting to
/// `~/.config/cydonia` — on macOS too, so a hand-edited settings.toml sits
/// where its neighbours do rather than in Application Support. Under a test,
/// a directory of the test process's own — see [`artifact::backup`].
pub fn dir() -> Result<PathBuf> {
    artifact::backup::config_dir()
}

/// What the TOML file at `path` holds, or the default for one that is missing
/// or does not read.
pub fn read_toml<T: serde::de::DeserializeOwned + Default>(path: Option<PathBuf>) -> T {
    path.and_then(|path| std::fs::read_to_string(path).ok())
        .and_then(|body| toml::from_str(&body).ok())
        .unwrap_or_default()
}

/// `value` as TOML at `path`, written whole — see [`artifact::fs::save`].
pub fn write_toml(path: &Path, value: &impl Serialize) -> Result<()> {
    Ok(artifact::fs::save(path, toml::to_string_pretty(value)?)?)
}

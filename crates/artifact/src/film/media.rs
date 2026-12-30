//! The files brought into a film: pictures and recordings in its [`DIR`], and
//! sounds in its [`sound::DIR`](crate::film::sound::DIR).

use crate::film::{Film, sound};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

/// Where a film's pictures and recordings are, in its directory. A shot's page
/// loads a copy in the shot's own.
pub const DIR: &str = "media";

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Kind {
    Picture,
    Recording,
    Sound,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct File {
    pub name: String,
    pub kind: Kind,
    /// Version of what it holds.
    pub revision: String,
    /// The shots with a copy of it, by their ids, in the order they play.
    /// Empty for a sound.
    pub shots: Vec<String>,
}

impl Kind {
    /// What the file at `path` is, by its extension; `None` for one a film
    /// does not take.
    pub fn of(path: &Path) -> Option<Self> {
        match path.extension()?.to_str()?.to_ascii_lowercase().as_str() {
            "png" | "jpg" | "jpeg" | "gif" | "webp" | "svg" => Some(Self::Picture),
            "mp4" | "mov" | "m4v" | "webm" => Some(Self::Recording),
            "wav" | "mp3" | "m4a" => Some(Self::Sound),
            _ => None,
        }
    }

    /// Where files of it are, in a film's directory.
    pub fn dir(self) -> &'static str {
        match self {
            Self::Picture | Self::Recording => DIR,
            Self::Sound => sound::DIR,
        }
    }

    /// As it is named to an agent.
    pub fn key(self) -> &'static str {
        match self {
            Self::Picture => "picture",
            Self::Recording => "recording",
            Self::Sound => "sound",
        }
    }
}

impl File {
    /// From the film's directory.
    pub fn path(&self) -> PathBuf {
        Path::new(self.kind.dir()).join(&self.name)
    }
}

impl Film {
    pub fn file(&self, name: &str) -> Option<&File> {
        self.files.iter().find(|file| file.name == name)
    }

    pub fn sound_files(&self) -> impl Iterator<Item = &File> {
        self.files.iter().filter(|file| file.kind == Kind::Sound)
    }

    /// Take file `name` out, with the sounds that play it. The copies its shots
    /// load stay.
    pub fn remove_file(&mut self, name: &str) {
        self.files.retain(|file| file.name != name);
        self.sounds.retain(|sound| sound.file != name);
    }

    /// Its pictures and recordings.
    pub fn media(&self) -> impl Iterator<Item = &File> {
        self.files.iter().filter(|file| file.kind != Kind::Sound)
    }
}

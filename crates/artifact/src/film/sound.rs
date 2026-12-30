//! A sound played with a film, from a file in the film's [`DIR`].

use crate::{error::Error, film::Film};
use serde::{Deserialize, Serialize};
use std::ops::Range;

/// Where a film's sound files are, in its directory.
pub const DIR: &str = "sounds";
/// The loudest a sound can be made, in hundredths of its file's own level.
pub const LOUDEST: u32 = 200;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Kind {
    Voice,
    Music,
    Effect,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Sound {
    /// Given by the film it is added to.
    pub id: String,
    pub kind: Kind,
    /// Its file's name in [`DIR`].
    pub file: String,
    /// The shot it is in and moves with; `None` for music, which is the
    /// film's.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub shot: Option<String>,
    /// From the start of its shot or the film, in milliseconds.
    pub start: u32,
    /// `None` to play its file to the end.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub end: Option<u32>,
    /// In hundredths of its file's own level, at most [`LOUDEST`].
    pub volume: u32,
    /// Its volume while a voice is on.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub under_voice: Option<u32>,
}

/// What to change of a sound; `None` leaves a part as it is.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SoundChange {
    pub start: Option<u32>,
    pub end: Option<u32>,
    pub volume: Option<u32>,
    pub under_voice: Option<u32>,
}

impl Kind {
    pub const ALL: [Self; 3] = [Self::Voice, Self::Music, Self::Effect];

    /// As it is written in a file and named in a call.
    pub fn key(self) -> &'static str {
        match self {
            Self::Voice => "voice",
            Self::Music => "music",
            Self::Effect => "effect",
        }
    }
}

impl Sound {
    /// Refused with a file that is not a name, with a shot for music or none
    /// for the others, where it ends as it starts, or too loud.
    pub fn checked(self) -> Result<Self, Error> {
        let name = !self.file.is_empty()
            && !matches!(self.file.as_str(), "." | "..")
            && !self.file.contains(['/', '\\', '\0']);
        let placed = self.shot.is_none() == (self.kind == Kind::Music);
        let long = self.end.is_none_or(|end| end > self.start);
        let quiet = [Some(self.volume), self.under_voice]
            .into_iter()
            .flatten()
            .all(|volume| volume <= LOUDEST);
        match name && placed && long && quiet {
            true => Ok(self),
            false => Err(Error::Sound),
        }
    }

    pub fn change(&mut self, change: &SoundChange) {
        self.start = change.start.unwrap_or(self.start);
        self.end = change.end.or(self.end);
        self.volume = change.volume.unwrap_or(self.volume);
        self.under_voice = change.under_voice.or(self.under_voice);
    }
}

impl Film {
    pub fn sound(&self, id: &str) -> Option<&Sound> {
        self.sounds.iter().find(|sound| sound.id == id)
    }

    /// The sounds that play, each with when it may, as [`Self::plays`] has
    /// it.
    pub fn soundtrack(&self) -> impl Iterator<Item = (&Sound, Range<u32>)> {
        self.sounds
            .iter()
            .filter_map(|sound| Some((sound, self.plays(sound)?)))
    }
}

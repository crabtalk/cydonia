//! Words over a film's picture for part of a shot.

use crate::{error::Error, film::Film, id};
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Caption {
    pub id: String,
    /// The shot it is in and moves with.
    pub shot: String,
    /// From the shot's start, in milliseconds.
    pub start: u32,
    pub end: u32,
    pub words: String,
}

/// A caption to be made.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct NewCaption {
    pub start: u32,
    pub end: u32,
    pub words: String,
}

impl NewCaption {
    /// Its words trimmed, refused with none or where it ends as it starts.
    pub fn checked(self) -> Result<Self, Error> {
        let words = self.words.trim().to_owned();
        match words.is_empty() || self.end <= self.start {
            true => Err(Error::Caption),
            false => Ok(Self { words, ..self }),
        }
    }
}

impl Film {
    /// Give shot `shot` exactly `captions`; `false` where it is not here.
    pub fn set_captions(&mut self, shot: &str, captions: &[NewCaption]) -> bool {
        if self.shot(shot).is_none() {
            return false;
        }
        self.captions.retain(|caption| caption.shot != shot);
        let base = id::mint();
        for new in captions {
            let id = id::suffixed(&base, |id| self.captions.iter().any(|held| held.id == id));
            self.captions.push(Caption {
                id,
                shot: shot.to_owned(),
                start: new.start,
                end: new.end,
                words: new.words.clone(),
            });
        }
        true
    }

    /// Have caption `id` say `words`, or take it out where they are empty;
    /// `false` where it is not here.
    pub fn word_caption(&mut self, id: &str, words: &str) -> bool {
        let Some(at) = self.captions.iter().position(|held| held.id == id) else {
            return false;
        };
        match words.trim() {
            "" => {
                self.captions.remove(at);
            }
            words => self.captions[at].words = words.to_owned(),
        }
        true
    }
}

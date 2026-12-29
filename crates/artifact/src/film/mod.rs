//! A film: shots in order, each an HTML page drawn for a given time.
//!
//! A shot's page is in `<film>/<shot>/<take>/`, one directory per version of
//! it.

use crate::{error::Error, stamp, web::Viewport};
#[cfg(feature = "store")]
use crate::{label, project};
use serde::{Deserialize, Serialize};
use std::path::PathBuf;

pub const DIR: &str = "films";
pub const FILE: &str = "film.toml";
pub const INDEX: &str = "index.html";
/// The shortest and the longest a shot can be, in milliseconds.
pub const LENGTHS: (u32, u32) = (100, 600_000);

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Film {
    #[serde(skip)]
    pub id: String,
    pub title: String,
    pub labels: Vec<String>,
    pub archived: bool,
    /// One of [`Viewport::FILMS`].
    pub size: Viewport,
    /// In the order they play.
    pub shots: Vec<Shot>,
    #[serde(skip)]
    pub number: Option<u64>,
    #[serde(skip)]
    pub version: Option<String>,
    #[serde(skip)]
    pub touched: u128,
    #[serde(skip)]
    pub revisions_loaded: bool,
}

impl Default for Film {
    fn default() -> Self {
        Self {
            id: String::new(),
            title: String::new(),
            labels: Vec::new(),
            archived: false,
            size: Viewport::WIDESCREEN,
            shots: Vec::new(),
            number: None,
            version: None,
            touched: 0,
            revisions_loaded: false,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Shot {
    pub id: String,
    pub title: String,
    /// What the shot is for, in a sentence.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub line: String,
    /// How long it plays, in milliseconds.
    pub length: u32,
    pub take: Take,
}

/// One version of a shot's page.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Take {
    pub id: String,
    /// The size its page is laid out for. In a film of another size it is
    /// scaled to cover the frame and cropped.
    pub size: Viewport,
    /// Version of the files used to invalidate what was drawn of them.
    #[serde(skip)]
    pub revision: Option<String>,
}

/// What a shot is made with.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct NewShot {
    pub title: String,
    pub line: String,
    pub length: u32,
}

/// What to change of a shot; `None` leaves a part as it is.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ShotChange {
    pub title: Option<String>,
    pub line: Option<String>,
    pub length: Option<u32>,
    /// Its page is now laid out for the film's size.
    pub fitted: bool,
}

impl Shot {
    /// Its page, from the film's directory.
    pub fn path(&self) -> PathBuf {
        self.dir().join(INDEX)
    }

    /// The directory of its page, from the film's.
    pub fn dir(&self) -> PathBuf {
        PathBuf::from(&self.id).join(&self.take.id)
    }
}

impl NewShot {
    /// Its title and line trimmed, refused with no title or a length out of
    /// [`LENGTHS`].
    pub fn checked(self) -> Result<Self, Error> {
        Ok(Self {
            title: title(&self.title)?,
            line: self.line.trim().to_owned(),
            length: length(self.length)?,
        })
    }
}

impl ShotChange {
    /// As [`NewShot::checked`], for the parts it changes.
    pub fn checked(self) -> Result<Self, Error> {
        Ok(Self {
            title: self.title.as_deref().map(title).transpose()?,
            line: self.line.map(|line| line.trim().to_owned()),
            length: self.length.map(length).transpose()?,
            fitted: self.fitted,
        })
    }
}

fn title(title: &str) -> Result<String, Error> {
    match title.trim() {
        "" => Err(Error::TitleEmpty),
        title => Ok(title.to_owned()),
    }
}

fn length(length: u32) -> Result<u32, Error> {
    let (least, most) = LENGTHS;
    match (least..=most).contains(&length) {
        true => Ok(length),
        false => Err(Error::ShotLength),
    }
}

impl Film {
    pub fn label(&self) -> &str {
        match self.title.trim() {
            "" => "Untitled film",
            title => title,
        }
    }

    pub fn created(&self) -> Option<u128> {
        stamp::named(&self.id)
    }

    /// How long it plays, in milliseconds.
    pub fn length(&self) -> u32 {
        self.shots.iter().map(|shot| shot.length).sum()
    }

    /// When shot `ix` starts, in milliseconds.
    pub fn start(&self, ix: usize) -> u32 {
        self.shots.iter().take(ix).map(|shot| shot.length).sum()
    }

    /// The shot playing at `at` milliseconds: the last one from the film's
    /// end on. `None` with no shots.
    pub fn shot_at(&self, at: u32) -> Option<usize> {
        let mut end = 0;
        self.shots
            .iter()
            .position(|shot| {
                end += shot.length;
                at < end
            })
            .or_else(|| self.shots.len().checked_sub(1))
    }

    pub fn shot(&self, id: &str) -> Option<&Shot> {
        self.shots.iter().find(|shot| shot.id == id)
    }

    /// Change shot `id` by `change`; `false` where it is not here.
    pub fn change(&mut self, id: &str, change: &ShotChange) -> bool {
        let size = self.size;
        let Some(shot) = self.shots.iter_mut().find(|shot| shot.id == id) else {
            return false;
        };
        if let Some(title) = &change.title {
            shot.title.clone_from(title);
        }
        if let Some(line) = &change.line {
            shot.line.clone_from(line);
        }
        if let Some(length) = change.length {
            shot.length = length;
        }
        if change.fitted {
            shot.take.size = size;
        }
        true
    }

    /// Put shot `id` at place `to` of the order, or last where that is past
    /// the end; `false` where it is not here.
    pub fn move_shot(&mut self, id: &str, to: usize) -> bool {
        let Some(from) = self.shots.iter().position(|shot| shot.id == id) else {
            return false;
        };
        let shot = self.shots.remove(from);
        self.shots.insert(to.min(self.shots.len()), shot);
        true
    }
}

#[cfg(feature = "store")]
impl Film {
    /// Normalise its labels and answer the file it is written as, with
    /// `version` set to that file's.
    pub fn seal(&mut self) -> Result<String, Error> {
        self.labels = label::normalize_all(&self.labels);
        let source = toml::to_string(self).map_err(anyhow::Error::from)?;
        self.version = Some(project::version(source.as_bytes()));
        Ok(source)
    }
}

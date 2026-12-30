//! A film: shots in order, each an HTML page drawn for a given time.
//!
//! A shot's page is in `<film>/<shot>/<take>/`, one directory per version of
//! it. Sound files are in `<film>/sounds/`, and the pictures and recordings
//! brought into the film in `<film>/media/`.

use crate::{
    error::Error,
    film::{caption::Caption, media::File, sound::Sound},
    stamp,
    web::Viewport,
};
#[cfg(feature = "store")]
use crate::{label, project};
use serde::{Deserialize, Serialize};
use std::{ops::Range, path::PathBuf};

pub mod caption;
pub mod media;
pub mod sound;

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
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub captions: Vec<Caption>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub sounds: Vec<Sound>,
    #[serde(skip)]
    pub number: Option<u64>,
    #[serde(skip)]
    pub version: Option<String>,
    #[serde(skip)]
    pub touched: u128,
    /// Version of the files in [`sound::DIR`], read with the shots'.
    #[serde(skip)]
    pub sounds_revision: Option<String>,
    /// The files in [`media::DIR`] and [`sound::DIR`], by name, read with the
    /// shots' revisions.
    #[serde(skip)]
    pub files: Vec<File>,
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
            captions: Vec::new(),
            sounds: Vec::new(),
            number: None,
            version: None,
            touched: 0,
            sounds_revision: None,
            files: Vec::new(),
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
    /// How long it plays, in milliseconds. Past its take's length the last
    /// frame is held.
    pub length: u32,
    /// The one that plays.
    pub take: Take,
    /// One made to replace it, until it is chosen or let go.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub next: Option<Take>,
}

/// One version of a shot's page.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Take {
    pub id: String,
    /// The size its page is laid out for. In a film of another size it is
    /// scaled to cover the frame and cropped.
    pub size: Viewport,
    /// How long its page was made to play, in milliseconds.
    pub length: u32,
    /// What is different in it from the one that plays, in a few words. Empty
    /// until it is ready to be chosen.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub note: String,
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
    /// The page being worked on, the next take's where there is one, is now
    /// laid out for the film's size.
    pub fitted: bool,
    /// `length` is what the page being worked on is now made to play for. The
    /// next take's is the shot's once it is chosen.
    pub timed: bool,
}

impl Shot {
    /// Its page, from the film's directory.
    pub fn path(&self) -> PathBuf {
        self.dir().join(INDEX)
    }

    /// The directory of its page, from the film's.
    pub fn dir(&self) -> PathBuf {
        self.dir_of(&self.take)
    }

    /// The directory of `take`'s page, from the film's.
    pub fn dir_of(&self, take: &Take) -> PathBuf {
        PathBuf::from(&self.id).join(&take.id)
    }

    /// The take that waits for a choice.
    pub fn offered(&self) -> Option<&Take> {
        self.next.as_ref().filter(|take| !take.note.is_empty())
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
            timed: self.timed,
        })
    }
}

/// `start` to `end`, each from the start of `limits`, cut at its end.
fn within(limits: &Range<u32>, start: u32, end: Option<u32>) -> Option<Range<u32>> {
    let from = limits.start.saturating_add(start);
    let to = end.map_or(limits.end, |end| {
        limits.start.saturating_add(end).min(limits.end)
    });
    (from < to).then_some(from..to)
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
            match shot.next.as_mut().filter(|_| change.timed) {
                Some(next) => next.length = length,
                None => {
                    shot.length = length;
                    if change.timed {
                        shot.take.length = length;
                    }
                }
            }
        }
        if change.fitted {
            shot.next.as_mut().unwrap_or(&mut shot.take).size = size;
        }
        true
    }

    /// Settle shot `id`'s next take `take`: it plays from now on, with `new`,
    /// or the one before stays. `false` where the shot has no such take.
    pub fn choose(&mut self, id: &str, take: &str, new: bool) -> bool {
        let Some(shot) = self.shots.iter_mut().find(|shot| shot.id == id) else {
            return false;
        };
        let Some(mut next) = shot.next.take_if(|next| next.id == take) else {
            return false;
        };
        if new {
            next.note.clear();
            shot.length = next.length;
            shot.take = next;
        }
        true
    }

    /// The film with shot `id`'s next take playing; `None` where it has none.
    pub fn trying(&self, id: &str) -> Option<Self> {
        let next = self.shot(id)?.next.as_ref()?.id.clone();
        let mut film = self.clone();
        film.choose(id, &next, true).then_some(film)
    }

    /// Shot `id` as it plays and as its next take would, each a film of its
    /// own, both as long as the longer, with its captions; its voice and its
    /// effects are in the first alone; `None` where it has no next take.
    pub fn compared(&self, id: &str) -> Option<[Self; 2]> {
        let shot = self.shot(id)?;
        let next = shot.next.as_ref()?;
        let length = shot.length.max(next.length);
        let alone = |take: &Take, made: u32| Self {
            shots: vec![Shot {
                length,
                take: Take {
                    length: made,
                    ..take.clone()
                },
                next: None,
                ..shot.clone()
            }],
            sounds: self
                .sounds
                .iter()
                .filter(|sound| sound.shot.is_some())
                .cloned()
                .collect(),
            ..self.clone()
        };
        let after = Self {
            sounds: Vec::new(),
            ..alone(next, next.length)
        };
        Some([alone(&shot.take, shot.take.length.min(shot.length)), after])
    }

    /// It as a new film `id`, titled `title` and `size`, with the takes that
    /// play.
    pub fn copied(&self, id: String, title: &str, size: Viewport) -> Self {
        let shots = self.shots.iter().map(|shot| Shot {
            next: None,
            ..shot.clone()
        });
        Self {
            id,
            title: title.into(),
            size,
            labels: self.labels.clone(),
            shots: shots.collect(),
            captions: self.captions.clone(),
            sounds: self.sounds.clone(),
            ..Self::default()
        }
    }

    /// Every take, in the order of the shots, one's next after it.
    pub fn takes(&self) -> impl Iterator<Item = &Take> {
        self.shots
            .iter()
            .flat_map(|shot| [&shot.take].into_iter().chain(&shot.next))
    }

    /// [`Self::takes`], to be changed.
    pub fn takes_mut(&mut self) -> impl Iterator<Item = &mut Take> {
        self.shots
            .iter_mut()
            .flat_map(|shot| [&mut shot.take].into_iter().chain(&mut shot.next))
    }

    /// Take shot `id` out, with its captions and its sounds; `false` where it
    /// is not here.
    pub fn remove_shot(&mut self, id: &str) -> bool {
        let held = self.shots.len();
        self.shots.retain(|shot| shot.id != id);
        self.captions.retain(|caption| caption.shot != id);
        self.sounds
            .retain(|sound| sound.shot.as_deref() != Some(id));
        self.shots.len() < held
    }

    /// Where shot `id` is in the film, from its start to its end.
    pub fn range(&self, id: &str) -> Option<Range<u32>> {
        let ix = self.shots.iter().position(|shot| shot.id == id)?;
        let start = self.start(ix);
        Some(start..start + self.shots[ix].length)
    }

    /// When `caption` is on, in the film's time, cut at its shot's end;
    /// `None` where none of it is.
    pub fn cue(&self, caption: &Caption) -> Option<Range<u32>> {
        let shot = self.range(&caption.shot)?;
        within(&shot, caption.start, Some(caption.end))
    }

    /// When `sound` may play, in the film's time, cut at its shot's end or
    /// the film's; `None` where none of it does. One whose file is shorter
    /// ends sooner.
    pub fn plays(&self, sound: &Sound) -> Option<Range<u32>> {
        let limits = match &sound.shot {
            Some(shot) => self.range(shot)?,
            None => 0..self.length(),
        };
        within(&limits, sound.start, sound.end)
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

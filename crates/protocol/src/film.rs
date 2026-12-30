//! The films of the projects a machine holds, as the `films` service carries
//! them, and the events that say one was listed, changed or removed.

use artifact::film::{Film, media::File};
use serde::{Deserialize, Serialize};
use std::path::PathBuf;

/// A film as the runtime holds it: the film, and what its own serialized form
/// leaves out.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Held {
    pub film: Film,
    pub id: String,
    pub number: Option<u64>,
    /// When it was last written, in milliseconds.
    pub touched: u128,
    /// The version a save of it is checked against.
    pub version: Option<String>,
    /// The revision of each of [`Film::takes`]' pages, once they are read.
    pub revisions: Option<Vec<Option<String>>>,
    /// The version of its sound files, read with them.
    pub sounds: Option<String>,
    /// The files brought into it, read with them.
    pub files: Vec<File>,
}

impl From<&Film> for Held {
    fn from(film: &Film) -> Self {
        Self {
            film: film.clone(),
            id: film.id.clone(),
            number: film.number,
            touched: film.touched,
            version: film.version.clone(),
            revisions: film
                .revisions_loaded
                .then(|| film.takes().map(|take| take.revision.clone()).collect()),
            sounds: film.sounds_revision.clone(),
            files: film.files.clone(),
        }
    }
}

impl From<Held> for Film {
    fn from(held: Held) -> Self {
        let mut film = Self {
            id: held.id,
            number: held.number,
            touched: held.touched,
            version: held.version,
            revisions_loaded: held.revisions.is_some(),
            sounds_revision: held.sounds,
            files: held.files,
            ..held.film
        };
        for (take, revision) in film.takes_mut().zip(held.revisions.into_iter().flatten()) {
            take.revision = revision;
        }
        film
    }
}

/// One project's films.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Shelf {
    pub project: PathBuf,
    /// Most recently written first, as listed when the project was read.
    pub films: Vec<Held>,
}

/// What a `films` call, or a read of a project's films off disk, changed.
/// Carried for the projects the runtime holds open.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum Event {
    /// The project's films, whole and in order: on opening it, and when a
    /// read off disk found one made or gone.
    Listed(Shelf),
    /// A film made, listed first, or changed: by a call, by another writer on
    /// disk, or with the revisions of its shots' pages read again.
    Changed {
        project: PathBuf,
        film: Box<Held>,
    },
    Removed {
        project: PathBuf,
        film: String,
    },
}

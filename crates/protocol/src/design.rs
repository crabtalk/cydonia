//! The designs of the projects a machine holds, as the `designs` service
//! carries them, and the events that say one was listed, changed or removed.

use artifact::design::Design;
use serde::{Deserialize, Serialize};
use std::path::PathBuf;

/// A design as the runtime holds it: the design, and what its own serialized
/// form leaves out.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Held {
    pub design: Design,
    pub id: String,
    pub number: Option<u64>,
    /// When it was last written, in milliseconds.
    pub touched: u128,
    /// The version a save of it is checked against.
    pub version: Option<String>,
    /// Each artboard's revision, in artboard order, once they are read.
    pub revisions: Option<Vec<Option<String>>>,
}

impl From<&Design> for Held {
    fn from(design: &Design) -> Self {
        Self {
            design: design.clone(),
            id: design.id.clone(),
            number: design.number,
            touched: design.touched,
            version: design.version.clone(),
            revisions: design.revisions_loaded.then(|| {
                design
                    .artboards
                    .iter()
                    .map(|artboard| artboard.revision.clone())
                    .collect()
            }),
        }
    }
}

impl From<Held> for Design {
    fn from(held: Held) -> Self {
        let mut design = Self {
            id: held.id,
            number: held.number,
            touched: held.touched,
            version: held.version,
            revisions_loaded: held.revisions.is_some(),
            ..held.design
        };
        for (artboard, revision) in design
            .artboards
            .iter_mut()
            .zip(held.revisions.into_iter().flatten())
        {
            artboard.revision = revision;
        }
        design
    }
}

/// One project's designs.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Shelf {
    pub project: PathBuf,
    /// Most recently written first, as listed when the project was read.
    pub designs: Vec<Held>,
}

/// What a `designs` call, or a read of a project's designs off disk, changed.
/// Carried for the projects the runtime holds open.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum Event {
    /// The project's designs, whole and in order: on opening it, and when a
    /// read off disk found one made or gone.
    Listed(Shelf),
    /// A design made, listed first, or changed by a call.
    Changed {
        project: PathBuf,
        design: Held,
    },
    /// A design as another writer left it on disk, or with its artboards'
    /// revisions read again.
    Read {
        project: PathBuf,
        design: Held,
    },
    Removed {
        project: PathBuf,
        design: String,
    },
}

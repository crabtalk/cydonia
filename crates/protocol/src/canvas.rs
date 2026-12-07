//! The canvases of the projects a machine holds, as the `canvases` service
//! carries them, and the events that say one was listed, changed or removed,
//! or answer an import.

use artifact::canvas::Canvas;
use serde::{Deserialize, Serialize};
use std::path::PathBuf;

/// A canvas as the runtime holds it: the canvas, and what its own serialized
/// form leaves out.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Held {
    pub canvas: Canvas,
    pub id: String,
    pub number: Option<u64>,
    /// When it was last written, in milliseconds.
    pub touched: u128,
    /// When it was made, in milliseconds, where that is known.
    pub created: Option<u128>,
    /// The version a save of it is checked against.
    pub version: Option<String>,
}

impl From<&Canvas> for Held {
    fn from(canvas: &Canvas) -> Self {
        Self {
            canvas: canvas.clone(),
            id: canvas.id.clone(),
            number: canvas.number,
            touched: canvas.touched,
            created: canvas.created,
            version: canvas.version.clone(),
        }
    }
}

impl From<Held> for Canvas {
    fn from(held: Held) -> Self {
        Self {
            id: held.id,
            number: held.number,
            touched: held.touched,
            created: held.created,
            version: held.version,
            ..held.canvas
        }
    }
}

/// One project's canvases.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Shelf {
    pub project: PathBuf,
    /// Most recently written first, as listed when the project was read.
    pub canvases: Vec<Held>,
}

/// What a `canvases` call, or a read of a project's canvases off disk,
/// changed. Carried for the projects the runtime holds open.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum Event {
    /// The project's canvases, whole and in order: on opening it, and when a
    /// read off disk found one made or gone.
    Listed(Shelf),
    /// A canvas made, listed first, or changed by a call.
    Changed {
        project: PathBuf,
        canvas: Held,
    },
    /// A canvas as another writer left it on disk.
    Read {
        project: PathBuf,
        canvas: Held,
    },
    /// A document saved over another writer's change, which disk kept: the
    /// canvas as disk holds it, without the saved document.
    Refused {
        project: PathBuf,
        canvas: Held,
    },
    Removed {
        project: PathBuf,
        canvas: String,
    },
    /// The answer to the `import` call carrying `ticket`: the canvas made,
    /// after its [`Event::Changed`], or why none was.
    Imported {
        project: PathBuf,
        ticket: u64,
        canvas: Result<Held, String>,
    },
}

impl Event {
    /// The ticket of the call it answers; `None` for every event but
    /// [`Event::Imported`].
    pub fn ticket(&self) -> Option<u64> {
        match self {
            Self::Imported { ticket, .. } => Some(*ticket),
            _ => None,
        }
    }
}

//! The boards of the projects a machine holds, as the `boards` service
//! carries them, and the events that say one was listed, changed or removed.

use artifact::board::Board;
use serde::{Deserialize, Serialize};
use std::path::PathBuf;

/// A board as the runtime holds it: the board, and what its own serialized
/// form leaves out.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Held {
    pub board: Board,
    pub description: String,
    pub number: Option<u64>,
    /// When it was last written, in milliseconds.
    pub touched: u128,
    /// When it was made, in milliseconds, where that is known.
    pub created: Option<u128>,
}

impl From<&Board> for Held {
    fn from(board: &Board) -> Self {
        Self {
            board: board.clone(),
            description: board.description.clone(),
            number: board.number,
            touched: board.touched,
            created: board.created,
        }
    }
}

impl From<Held> for Board {
    fn from(held: Held) -> Self {
        Self {
            description: held.description,
            number: held.number,
            touched: held.touched,
            created: held.created,
            ..held.board
        }
    }
}

/// One project's boards.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Shelf {
    pub project: PathBuf,
    /// Most recently written first, as listed when the project was read.
    pub boards: Vec<Held>,
}

/// What a `boards` call, or a read of a project's boards off disk, changed.
/// Carried for the projects the runtime holds open.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum Event {
    /// The project's boards, whole and in order: on opening it, and when a
    /// read off disk found one made or gone.
    Listed(Shelf),
    /// A board made, listed first, or changed by a call.
    Changed {
        project: PathBuf,
        board: Held,
    },
    /// A board as another writer left it on disk.
    Read {
        project: PathBuf,
        board: Held,
    },
    /// A write that did not land on the board as another writer left it on
    /// disk, and was dropped: the board as disk holds it.
    Refused {
        project: PathBuf,
        board: Held,
    },
    Removed {
        project: PathBuf,
        board: String,
    },
}

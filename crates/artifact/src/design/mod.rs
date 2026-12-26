use crate::{error::Error, stamp, web::Viewport};
#[cfg(feature = "store")]
use crate::{label, project};
use serde::{Deserialize, Serialize};
use std::{collections::HashSet, path::PathBuf};

#[cfg(feature = "store")]
mod export;
#[cfg(feature = "store")]
mod inline;
#[cfg(feature = "store")]
pub mod pdf;
#[cfg(feature = "store")]
pub mod pptx;
#[cfg(feature = "store")]
pub use export::Package;

pub const DIR: &str = "designs";
pub const FILE: &str = "design.toml";
pub const INDEX: &str = "index.html";

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Design {
    #[serde(skip)]
    pub id: String,
    pub title: String,
    pub labels: Vec<String>,
    pub archived: bool,
    pub viewport: Viewport,
    #[serde(alias = "pages")]
    pub artboards: Vec<Artboard>,
    #[serde(skip)]
    pub number: Option<u64>,
    #[serde(skip)]
    pub version: Option<String>,
    #[serde(skip)]
    pub touched: u128,
    #[serde(skip)]
    pub revisions_loaded: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Artboard {
    pub id: String,
    pub title: String,
    /// The row it sits in. Without one, it sits in the row of the artboard
    /// before it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub row: Option<u32>,
    /// The column it sits in. Without one, it follows the artboard before it
    /// in the same row, or starts its row.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub column: Option<u32>,
    /// What its presenter says over it.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub note: String,
    /// Version of the files used to invalidate a rendered preview.
    #[serde(skip)]
    pub revision: Option<String>,
}

/// Where an artboard sits on the canvas. Rows and columns are counted, not
/// measured: a column is the viewport's width and a row is as tall as its
/// tallest artboard.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub struct Cell {
    pub row: u32,
    pub column: u32,
}

impl Artboard {
    pub fn new(id: String, title: &str) -> Self {
        Self {
            id,
            title: title.into(),
            row: None,
            column: None,
            note: String::new(),
            revision: None,
        }
    }

    pub fn path(&self) -> PathBuf {
        PathBuf::from(&self.id).join(INDEX)
    }

    pub fn place(&mut self, cell: Cell) {
        (self.row, self.column) = (Some(cell.row), Some(cell.column));
    }
}

impl Design {
    pub fn label(&self) -> &str {
        let title = self.title.trim();
        if title.is_empty() {
            "Untitled design"
        } else {
            title
        }
    }

    pub fn created(&self) -> Option<u128> {
        stamp::named(&self.id)
    }

    /// Each artboard's cell, in artboard order. No two share one: an artboard
    /// that names both its row and its column claims it first, in order, and
    /// the rest take the next free column along their row.
    pub fn cells(&self) -> Vec<Cell> {
        let mut taken = HashSet::new();
        let mut cells: Vec<Option<Cell>> = self
            .artboards
            .iter()
            .map(|artboard| {
                let cell = Cell {
                    row: artboard.row?,
                    column: artboard.column?,
                };
                taken.insert(cell).then_some(cell)
            })
            .collect();
        let mut before: Option<Cell> = None;
        for (artboard, cell) in self.artboards.iter().zip(&mut cells) {
            let placed = *cell.get_or_insert_with(|| {
                let row = artboard.row.or(before.map(|cell| cell.row)).unwrap_or(0);
                let mut column = artboard.column.unwrap_or(match before {
                    Some(before) if before.row == row => before.column + 1,
                    _ => 0,
                });
                while taken.contains(&Cell { row, column }) {
                    column += 1;
                }
                let cell = Cell { row, column };
                taken.insert(cell);
                cell
            });
            before = Some(placed);
        }
        cells.into_iter().flatten().collect()
    }

    /// The artboards row by row, each row left to right.
    pub fn in_order(&self) -> Vec<&Artboard> {
        let mut placed: Vec<_> = self.cells().into_iter().zip(&self.artboards).collect();
        placed.sort_by_key(|(cell, _)| *cell);
        placed.into_iter().map(|(_, artboard)| artboard).collect()
    }

    /// Call artboard `id` `title`, trimmed.
    pub fn rename_artboard(&mut self, id: &str, title: &str) -> Result<(), Error> {
        let title = title.trim();
        if title.is_empty() {
            return Err(Error::TitleEmpty);
        }
        let artboard = self
            .artboards
            .iter_mut()
            .find(|held| held.id == id)
            .ok_or_else(|| Error::NotFound {
                what: "artboard",
                named: id.to_owned(),
            })?;
        artboard.title = title.to_owned();
        Ok(())
    }

    /// Put artboard `id` at `cell`, every other artboard keeping the cell it
    /// has now. One already there, and those right of it along the row, move
    /// one column right to make room.
    pub fn place(&mut self, id: &str, cell: Cell) {
        let cells = self.cells();
        let Some(moving) = self.artboards.iter().position(|artboard| artboard.id == id) else {
            return;
        };
        let mut row: Vec<u32> = cells
            .iter()
            .enumerate()
            .filter(|&(index, at)| index != moving && at.row == cell.row)
            .map(|(_, at)| at.column)
            .collect();
        row.sort_unstable();
        let mut free = cell.column;
        let mut pushed = HashSet::new();
        for column in row {
            if column == free {
                pushed.insert(column);
                free += 1;
            }
        }
        for (index, (artboard, at)) in self.artboards.iter_mut().zip(cells).enumerate() {
            let at = match index == moving {
                true => cell,
                false if at.row == cell.row && pushed.contains(&at.column) => Cell {
                    column: at.column + 1,
                    ..at
                },
                false => at,
            };
            artboard.place(at);
        }
    }
}

#[cfg(feature = "store")]
impl Design {
    /// Normalise its labels and answer the file it is written as, with
    /// `version` set to that file's.
    pub fn seal(&mut self) -> Result<String, Error> {
        self.labels = label::normalize_all(&self.labels);
        let source = toml::to_string(self).map_err(anyhow::Error::from)?;
        self.version = Some(project::version(source.as_bytes()));
        Ok(source)
    }
}

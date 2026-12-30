//! What the services a window answers carry: the pages its browser tabs and
//! artboards show, and the entries it has on screen; and which of those
//! services a controller serves.

use artifact::kind::Kind;
use serde::{Deserialize, Serialize};
use std::{fmt, path::PathBuf};

/// The most pictures one call of [`frames`](crate::frames) draws.
pub const MAX_FRAMES: usize = 16;

/// A window service a controller serves.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Served {
    /// [`browser`](crate::browser).
    Browser,
    /// [`artboards`](crate::artboards).
    Artboards,
    /// [`frames`](crate::frames).
    Frames,
    /// [`terminals`](crate::terminals).
    Terminals,
    /// [`editors`](crate::editors).
    Editors,
    /// [`focus`](crate::focus).
    Focus,
}

/// An entry the window is showing: an article, a board or a table.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Shown {
    pub project: PathBuf,
    /// Never [`Kind::Session`].
    pub kind: Kind,
    pub id: String,
    /// Whether it is the pane with the focus. Always set on a lone entry.
    pub focused: bool,
}

/// An app's page the user has open, and what it last said it shows.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Viewed {
    /// The name of the MCP server it is from.
    pub server: String,
    pub title: String,
    /// In the page's own words.
    pub says: String,
}

/// What the user has selected in an entry the window is showing.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Selected {
    pub project: PathBuf,
    pub kind: Kind,
    pub number: Option<u64>,
    /// What it is, and where in the entry.
    pub what: String,
}

/// What a tool asks of a page.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum Act {
    /// The project's browser tabs, and the app pages it reaches.
    Tabs,
    /// Load `url` in the tab named, or in a new one, and read it.
    Open(String),
    Read,
    Screenshot,
    Evaluate(String),
    Inspect(Target),
    Click(usize),
    Type {
        element: usize,
        text: String,
        enter: bool,
    },
    /// Screenfuls down; negative goes up.
    Scroll(f64),
    /// What the page has logged.
    Console {
        levels: Vec<Level>,
        since: u64,
    },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum Target {
    Element(usize),
    Selector(String),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Level {
    Debug,
    Log,
    Info,
    Warn,
    Error,
}

impl Level {
    pub const ALL: [Self; 5] = [Self::Debug, Self::Log, Self::Info, Self::Warn, Self::Error];
}

impl fmt::Display for Level {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Debug => "debug",
            Self::Log => "log",
            Self::Info => "info",
            Self::Warn => "warn",
            Self::Error => "error",
        })
    }
}

/// A page that is not a browser tab: a canvas's web frame or a design's
/// artboard.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum Artboard {
    Frame {
        canvas: String,
        number: u64,
        node: String,
    },
    Design {
        design: String,
        number: u64,
        artboard: String,
    },
}

/// What a page answered: the lines a model reads, and the pictures taken.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Page {
    pub text: String,
    pub images: Vec<Image>,
}

impl Page {
    pub fn said(text: impl Into<String>) -> Self {
        Self {
            text: text.into(),
            images: Vec::new(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Image {
    /// Base64-encoded image bytes.
    pub data: String,
    pub mime_type: String,
}

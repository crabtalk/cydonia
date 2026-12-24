//! What the `apps` service answers: the apps a machine's MCP servers offer to
//! open, an app's page, and what its server says to the calls the page makes.

use artifact::session::chat::AppCall;
use serde::{Deserialize, Serialize};
use std::path::PathBuf;

/// A tool of a server's that the user may open by hand, its page a place to
/// start from.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct App {
    /// The server's name in Settings › MCP, or what a loaded app is asked by.
    pub server: String,
    /// Empty for a loaded app, whose first tool with a page to open is found
    /// as it opens.
    pub tool: String,
    /// What the server calls it to a person.
    pub title: String,
    /// Where it is loaded from a folder of this machine.
    #[serde(default)]
    pub local: Option<Local>,
}

/// An app built here and served by the local `crab node`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Local {
    /// The directory holding its `crab.toml`.
    pub folder: PathBuf,
    pub build: Build,
}

/// How the last build of a loaded app stands.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Build {
    /// Not built since the runtime started.
    Waiting,
    Building,
    /// What `crab` said of why.
    Failed(String),
    /// The digest of what the node now serves.
    Ready(String),
}

/// A `ui://` page as its server gave it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Page {
    pub html: String,
    pub reach: Reach,
    /// Whether the page asks for a border around it, where it says.
    pub border: Option<bool>,
}

/// The origins outside the page it says it uses. One left out of these is one
/// it is not to reach.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Reach {
    /// Fetched from, by script.
    pub connect: Vec<String>,
    /// Scripts, styles, pictures, fonts and media loaded from.
    pub resource: Vec<String>,
    /// Framed.
    pub frame: Vec<String>,
    /// Its `<base>`.
    pub base: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Event {
    /// All the apps the machine's servers offer, after a change to them.
    Listed(Vec<App>),
    /// What opening an app came to.
    Opened {
        ticket: u64,
        call: Result<AppCall, String>,
    },
    /// What the app's last opening came to, where it was kept.
    Kept { ticket: u64, call: Option<AppCall> },
    Page {
        ticket: u64,
        page: Result<Page, String>,
    },
    /// The result of a page's request, or the JSON-RPC error it got, each as
    /// JSON.
    Answered {
        ticket: u64,
        answer: Result<String, String>,
    },
}

impl Event {
    /// The ticket of the call it answers.
    pub fn ticket(&self) -> Option<u64> {
        match self {
            Self::Listed(_) => None,
            Self::Opened { ticket, .. }
            | Self::Kept { ticket, .. }
            | Self::Page { ticket, .. }
            | Self::Answered { ticket, .. } => Some(*ticket),
        }
    }
}

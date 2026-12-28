//! What the `apps` service answers: the apps a machine's MCP servers have, an
//! app's page, and what its server says to the calls the page makes.

use artifact::session::chat::{AppCall, AppData};
use serde::{Deserialize, Serialize};

/// A server that has pages.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct App {
    /// The server's name in Settings › MCP.
    pub server: String,
    /// What the server calls itself to a person, or its name.
    pub title: String,
    /// The server's own icon: a small PNG, in base64.
    pub icon: Option<String>,
    /// In the server's order. Never empty.
    pub pages: Vec<Screen>,
}

impl App {
    /// The first page the user may open.
    pub fn opens(&self) -> Option<&Screen> {
        self.pages.iter().find(|page| page.direct)
    }
}

/// One page of an app's, named by the tool that opens it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Screen {
    pub tool: String,
    /// What the server calls it to a person.
    pub title: String,
    /// Whether the user may open it with no call of an agent's before it.
    pub direct: bool,
}

/// Why an app did not open.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Unopened {
    /// Its server wants the user to sign in.
    SignIn,
    /// Its server could not be connected to, and why.
    Unreached(String),
    /// Its tool was refused or failed, in the server's own words.
    Failed(String),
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
    /// All the apps the machine's servers have, after a change to them.
    Listed(Vec<App>),
    /// The server named so said its tools or pages changed.
    Changed(String),
    /// What opening an app came to.
    Opened {
        ticket: u64,
        call: Result<AppCall, Unopened>,
    },
    /// What the app's last opening came to, where it was kept.
    Kept { ticket: u64, call: Option<AppCall> },
    Page {
        ticket: u64,
        page: Result<Page, String>,
    },
    /// What a session's call is drawn from, or why it cannot be read.
    Data {
        ticket: u64,
        data: Result<AppData, String>,
    },
    /// What a page saved of its place, as JSON, or why it cannot be read.
    Placed {
        ticket: u64,
        state: Result<Option<String>, String>,
    },
    /// A page's place is on disk, or why it is not.
    PlaceSaved {
        ticket: u64,
        saved: Result<(), String>,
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
            Self::Listed(_) | Self::Changed(_) => None,
            Self::Opened { ticket, .. }
            | Self::Kept { ticket, .. }
            | Self::Page { ticket, .. }
            | Self::Data { ticket, .. }
            | Self::Placed { ticket, .. }
            | Self::PlaceSaved { ticket, .. }
            | Self::Answered { ticket, .. } => Some(*ticket),
        }
    }
}

//! What the `apps` service answers: an MCP App's page, and what its server
//! says to the calls the page makes.

use serde::{Deserialize, Serialize};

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
    pub fn ticket(&self) -> u64 {
        match self {
            Self::Page { ticket, .. } | Self::Answered { ticket, .. } => *ticket,
        }
    }
}

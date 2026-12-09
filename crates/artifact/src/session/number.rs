//! What a session is called by: its number among the project's entries
//! (`#43`), or its agent's handle and its number among that agent's sessions
//! in the project (`@claude#3`).

use crate::reference::{Reference, Span, Target, Within};
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub struct Number {
    /// The agent's handle; `None` for a project number.
    pub agent: Option<String>,
    pub n: u64,
}

impl Number {
    /// A project number, `#n`.
    pub fn project(n: u64) -> Self {
        Self { agent: None, n }
    }

    /// The agent `handle`'s session `n`, `@handle#n`.
    pub fn agent(handle: impl Into<String>, n: u64) -> Self {
        Self {
            agent: Some(handle.into()),
            n,
        }
    }

    /// The reference naming it, or its `turns`, in `project`, or in the
    /// project it is written in.
    pub fn reference<'a>(&'a self, project: Option<&'a str>, turns: Option<Span>) -> Reference<'a> {
        Reference {
            project,
            target: match &self.agent {
                Some(handle) => Target::Agent {
                    handle,
                    session: Some((self.n, turns)),
                },
                None => Target::Entry {
                    number: self.n,
                    within: turns.map(Within::Span),
                },
            },
        }
    }
}

/// `#43` or `@claude#3`.
impl std::fmt::Display for Number {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        self.reference(None, None).fmt(f)
    }
}

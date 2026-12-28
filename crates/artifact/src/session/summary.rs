//! What a listing of sessions reads: a [`Record`] without its transcript, and
//! the preview line the transcript would give. Kept in the project's
//! `state.db` by [`crate::session::index`].

use crate::session::{chat, mode::Mode, number::Number, record::Record};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

/// A session as a listing shows it. Its fields are the [`Record`]'s of the
/// same name.
#[derive(Clone, Serialize, Deserialize)]
pub struct Summary {
    pub id: String,
    #[serde(skip)]
    pub number: Option<Number>,
    pub agent: String,
    pub agent_id: Option<String>,
    pub identity: Option<String>,
    pub mode: Mode,
    pub session: Option<String>,
    pub title: String,
    pub name: Option<String>,
    pub updated: u64,
    pub closed: bool,
    pub labels: Vec<String>,
    pub sent_at: BTreeMap<usize, u64>,
    /// [`chat::preview`] of the transcript.
    pub preview: String,
    /// [`chat::failed`] of the transcript.
    #[serde(default)]
    pub failed: bool,
}

impl Summary {
    /// What it is called: the name given it, else its title.
    pub fn label(&self) -> &str {
        self.name.as_deref().unwrap_or(&self.title)
    }
}

impl From<&Record> for Summary {
    fn from(record: &Record) -> Self {
        Self {
            id: record.id.clone(),
            number: record.number.clone(),
            agent: record.agent.clone(),
            agent_id: record.agent_id.clone(),
            identity: record.identity.clone(),
            mode: record.mode,
            session: record.session.clone(),
            title: record.title.clone(),
            name: record.name.clone(),
            updated: record.updated,
            closed: record.closed,
            labels: record.labels.clone(),
            sent_at: record.sent_at.clone(),
            preview: chat::preview(&record.items),
            failed: chat::failed(&record.items),
        }
    }
}

/// The record of a summary's session with no transcript: no items, no fork,
/// no replay, no draft and no send times.
impl From<Summary> for Record {
    fn from(summary: Summary) -> Self {
        Self {
            id: summary.id,
            number: summary.number,
            agent: summary.agent,
            agent_id: summary.agent_id,
            identity: summary.identity,
            mode: summary.mode,
            session: summary.session,
            title: summary.title,
            name: summary.name,
            updated: summary.updated,
            closed: summary.closed,
            labels: summary.labels,
            fork: None,
            replay: None,
            draft: String::new(),
            items: Vec::new(),
            sent_at: BTreeMap::new(),
        }
    }
}

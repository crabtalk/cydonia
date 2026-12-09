//! What a session is filed as: what it ran on, what it is called, and the
//! transcript it got to.
//!
//! Written as the session changes rather than when it ends, so a session
//! survives a crash and not just an orderly quit.

use crate::session::{chat::ChatItem, mode::Mode, number::Number};
use serde::{Deserialize, Serialize};
use std::{
    collections::BTreeMap,
    time::{Duration, SystemTime, UNIX_EPOCH},
};

#[derive(Clone, Serialize, Deserialize)]
#[serde(remote = "Self")]
pub struct Record {
    /// What names this session here, minted when its file is and never moving
    /// after. Not [`Record::session`]: that one is the agent's, absent until
    /// the session first reaches one, and gone the moment the agent forgets
    /// it. This is ours, and it is what a reader asks for a session by.
    ///
    /// Defaulted, and filled from the file's own name for a session written
    /// before ids existed — see [`crate::id`].
    #[serde(default)]
    pub id: String,
    #[serde(skip)]
    pub number: Option<Number>,
    /// The agent it runs on, by the name `settings.toml` gives it.
    ///
    /// Kept for a reader, and as the fallback for a record written before
    /// [`Record::agent_id`] — a name is registry metadata and moves under the
    /// session holding it, which is what the id is for.
    pub agent: String,
    /// The agent's registry id — `claude-acp` — which is what actually names
    /// it. Absent on a record written before this was stored; resolving falls
    /// back to [`Record::agent`] there.
    ///
    /// A display name is the publisher's to change, and one that changed used
    /// to strand every session opened under the old one: the agent was right
    /// there in `settings.toml` under its new name and nothing matched it.
    #[serde(default)]
    pub agent_id: Option<String>,
    /// The id of the agent identity it runs as. None is a session no identity
    /// owns; an id no identity on this machine holds is an orphaned one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub identity: Option<String>,
    #[serde(default)]
    pub mode: Mode,
    /// The agent's own id for the session, which is what `session/load`
    /// resumes. Absent when the session never reached an agent.
    #[serde(default)]
    pub session: Option<String>,
    pub title: String,
    pub name: Option<String>,
    /// Seconds since the epoch — `SystemTime` has no serialization of its own,
    /// and this file is read by a later build than wrote it.
    pub updated: u64,
    /// Whether the user archived it. A closed session sinks below the ones
    /// still going on, and typing into it brings it back.
    #[serde(default)]
    pub closed: bool,
    /// Its labels, normalised — see [`crate::label`].
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub labels: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fork: Option<ForkOrigin>,
    /// The article this session was opened under, by id. It moves to another
    /// project with the article and is removed with it — see
    /// `article::move_to`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub article: Option<String>,
    /// Items before this index have not reached the agent's session yet, and
    /// go to it as history with the next prompt. Cleared by the first turn
    /// that finishes.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub replay: Option<usize>,
    /// What is typed and not yet sent. Kept beside the record by its backend,
    /// never in it; read here from a record written before that.
    #[serde(default, skip_serializing)]
    pub draft: String,
    pub items: Vec<ChatItem>,
    /// User message item indices mapped to Unix seconds.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub sent_at: BTreeMap<usize, u64>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ForkOrigin {
    pub session: String,
    pub title: String,
    /// [`Record::replay`] as a record written before it kept it: read, never
    /// written.
    #[serde(default, skip_serializing)]
    before: usize,
    #[serde(default, skip_serializing)]
    pending: bool,
}

impl ForkOrigin {
    pub fn new(session: String, title: String) -> Self {
        Self {
            session,
            title,
            before: 0,
            pending: false,
        }
    }
}

impl Record {
    /// What it is called: the name given it, else its title.
    pub fn label(&self) -> &str {
        self.name.as_deref().unwrap_or(&self.title)
    }

    /// Copy history before a user message and leave that message as an editable draft.
    pub fn fork_at(&self, before: usize) -> Option<Self> {
        if self.mode == Mode::Terminal {
            return None;
        }
        let ChatItem::User(draft) = self.items.get(before)? else {
            return None;
        };
        let title = self.label().to_owned();
        Some(Self {
            id: String::new(),
            number: None,
            agent: self.agent.clone(),
            agent_id: self.agent_id.clone(),
            identity: self.identity.clone(),
            mode: self.mode,
            session: None,
            title: format!(
                "Fork of {}",
                if title.is_empty() {
                    &self.agent
                } else {
                    &title
                }
            ),
            name: None,
            updated: crate::stamp::seconds(),
            closed: false,
            labels: self.labels.clone(),
            fork: Some(ForkOrigin::new(self.id.clone(), title)),
            article: None,
            replay: Some(before),
            draft: draft.clone(),
            items: self.items[..before].to_vec(),
            sent_at: self
                .sent_at
                .range(..before)
                .map(|(ix, at)| (*ix, *at))
                .collect(),
        })
    }

    pub fn at(&self) -> SystemTime {
        UNIX_EPOCH + Duration::from_secs(self.updated)
    }
}

impl Serialize for Record {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        Record::serialize(self, serializer)
    }
}

impl<'de> Deserialize<'de> for Record {
    /// Lifts [`Record::replay`] out of the fork, where a record written
    /// before it existed kept it.
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let mut record = Record::deserialize(deserializer)?;
        if let Some(fork) = &mut record.fork
            && std::mem::take(&mut fork.pending)
        {
            record.replay = record.replay.or(Some(fork.before));
        }
        Ok(record)
    }
}

//! What a listing of sessions reads: a [`Record`] without its transcript, and
//! the preview line the transcript would give.
//!
//! Summaries are kept in the project's `state.db`, a row per session file
//! stamped with that file's length and modification time. A file whose stamp
//! no longer matches, or that has no row, is read whole and its row
//! rewritten. Everything here can be rebuilt from the session files.

use crate::{
    project::fs,
    session::{chat, mode::Mode, record::Record},
};
use anyhow::Result;
use rusqlite::{Connection, params};
use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeMap, HashMap, HashSet},
    path::Path,
    time::{Duration, UNIX_EPOCH},
};

/// The shape of [`Summary`] the rows hold. A row of another shape, or one that
/// no longer parses, is read as missing.
const SHAPE: i64 = 1;

const DDL: &str = "
CREATE TABLE IF NOT EXISTS session_summaries (
    file TEXT PRIMARY KEY,
    len INTEGER NOT NULL,
    modified INTEGER NOT NULL,
    shape INTEGER NOT NULL,
    summary TEXT NOT NULL
);
";

/// A session as a listing shows it. Its fields are the [`Record`]'s of the
/// same name.
#[derive(Clone, Serialize, Deserialize)]
pub struct Summary {
    pub id: String,
    #[serde(skip)]
    pub number: Option<u64>,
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
    pub article: Option<String>,
    pub sent_at: BTreeMap<usize, u64>,
    /// [`chat::preview`] of the transcript.
    pub preview: String,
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
            number: record.number,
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
            article: record.article.clone(),
            sent_at: record.sent_at.clone(),
            preview: chat::preview(&record.items),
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
            article: summary.article,
            replay: None,
            draft: String::new(),
            items: Vec::new(),
            sent_at: BTreeMap::new(),
        }
    }
}

/// A session file's length and modification time, in nanoseconds since the
/// epoch.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) struct Stamp {
    len: i64,
    modified: i64,
}

impl Stamp {
    pub(crate) fn of(path: &Path) -> Option<Self> {
        let metadata = std::fs::metadata(path).ok()?;
        let modified = metadata
            .modified()
            .ok()?
            .duration_since(UNIX_EPOCH)
            .unwrap_or(Duration::ZERO);
        Some(Self {
            len: i64::try_from(metadata.len()).ok()?,
            modified: i64::try_from(modified.as_nanos()).ok()?,
        })
    }
}

/// The summaries in a project's `state.db`.
pub(crate) struct Index {
    connection: Connection,
    /// Every row, by file name: its stamp and the summary kept at it.
    kept: HashMap<String, (Stamp, Summary)>,
}

impl Index {
    pub(crate) fn open(project: &fs::Project) -> Result<Self> {
        let connection = Connection::open(project.state()?)?;
        connection.busy_timeout(Duration::from_secs(5))?;
        connection.execute_batch(DDL)?;
        let kept = {
            let mut query = connection
                .prepare("SELECT file, len, modified, shape, summary FROM session_summaries")?;
            query
                .query_map([], |row| {
                    Ok((
                        row.get::<_, String>(0)?,
                        Stamp {
                            len: row.get(1)?,
                            modified: row.get(2)?,
                        },
                        row.get::<_, i64>(3)?,
                        row.get::<_, String>(4)?,
                    ))
                })?
                .filter_map(|row| row.ok())
                .filter(|(_, _, shape, _)| *shape == SHAPE)
                .filter_map(|(file, stamp, _, summary)| {
                    Some((file, (stamp, serde_json::from_str(&summary).ok()?)))
                })
                .collect()
        };
        Ok(Self { connection, kept })
    }

    /// The summary kept for `file`, when it was kept at this stamp.
    pub(crate) fn get(&self, file: &str, stamp: Stamp) -> Option<Summary> {
        self.kept
            .get(file)
            .filter(|(kept, _)| *kept == stamp)
            .map(|(_, summary)| summary.clone())
    }

    /// Write `fresh` and drop the rows of files not in `files`, in one
    /// transaction.
    pub(crate) fn update(
        &mut self,
        fresh: &[(String, Stamp, Summary)],
        files: &HashSet<String>,
    ) -> Result<()> {
        let stale: Vec<&String> = self
            .kept
            .keys()
            .filter(|file| !files.contains(*file))
            .collect();
        if fresh.is_empty() && stale.is_empty() {
            return Ok(());
        }
        let tx = self.connection.transaction()?;
        for file in stale {
            tx.execute("DELETE FROM session_summaries WHERE file = ?1", [file])?;
        }
        for (file, stamp, summary) in fresh {
            tx.execute(
                "INSERT INTO session_summaries (file, len, modified, shape, summary)
                 VALUES (?1, ?2, ?3, ?4, ?5)
                 ON CONFLICT (file) DO UPDATE SET
                    len = excluded.len, modified = excluded.modified,
                    shape = excluded.shape, summary = excluded.summary",
                params![
                    file,
                    stamp.len,
                    stamp.modified,
                    SHAPE,
                    serde_json::to_string(summary)?
                ],
            )?;
        }
        tx.commit()?;
        Ok(())
    }
}

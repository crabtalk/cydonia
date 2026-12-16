//! Stable, project-wide numbers alongside each entry's storage identity.

use crate::{
    kind::Kind,
    project::{Project, fs},
    session::number::Number,
    table::store::Data,
};
use anyhow::Result;
use rusqlite::{Connection, OptionalExtension, TransactionBehavior, params};
use std::{path::Path, time::Duration};

pub struct Registry(Connection);

impl Registry {
    pub fn open(project: &Path) -> Result<Self> {
        let path = fs::Project::new(project).state()?;
        let connection = Connection::open(path)?;
        connection.busy_timeout(Duration::from_secs(5))?;
        connection.execute_batch(
            "CREATE TABLE IF NOT EXISTS entries (
                number INTEGER PRIMARY KEY AUTOINCREMENT,
                kind TEXT NOT NULL,
                id TEXT,
                UNIQUE(kind, id)
            );
            CREATE TABLE IF NOT EXISTS agent_sessions (
                handle TEXT NOT NULL,
                number INTEGER NOT NULL,
                id TEXT UNIQUE,
                PRIMARY KEY (handle, number)
            )",
        )?;
        Ok(Self(connection))
    }

    pub fn number(&mut self, kind: Kind, id: &str) -> Result<u64> {
        if let Some(number) = self
            .0
            .query_row(
                "SELECT number FROM entries WHERE kind = ?1 AND id = ?2",
                [kind.key(), id],
                |row| row.get::<_, i64>(0).map(|number| number as u64),
            )
            .optional()?
        {
            return Ok(number);
        }
        let tx = self
            .0
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        tx.execute(
            "INSERT INTO entries (kind, id) VALUES (?1, ?2) ON CONFLICT DO NOTHING",
            [kind.key(), id],
        )?;
        let number = tx.query_row(
            "SELECT number FROM entries WHERE kind = ?1 AND id = ?2",
            [kind.key(), id],
            |row| row.get::<_, i64>(0).map(|number| number as u64),
        )?;
        tx.commit()?;
        Ok(number)
    }

    /// The number `id` was issued, issuing none.
    pub fn issued(&self, kind: Kind, id: &str) -> Result<Option<u64>> {
        Ok(self
            .0
            .query_row(
                "SELECT number FROM entries WHERE kind = ?1 AND id = ?2",
                [kind.key(), id],
                |row| row.get::<_, i64>(0).map(|number| number as u64),
            )
            .optional()?)
    }

    /// What session `id` is called by: its agent number, else its project
    /// number. A session holding neither is issued a project number where it
    /// has no agent, and left without one where it has.
    pub fn session(&mut self, id: &str, agent: bool) -> Result<Option<Number>> {
        let held = self
            .0
            .query_row(
                "SELECT handle, number FROM agent_sessions WHERE id = ?1",
                [id],
                |row| {
                    Ok(Number::agent(
                        row.get::<_, String>(0)?,
                        row.get::<_, i64>(1)? as u64,
                    ))
                },
            )
            .optional()?;
        if held.is_some() {
            return Ok(held);
        }
        if let Some(n) = self.issued(Kind::Session, id)? {
            return Ok(Some(Number::project(n)));
        }
        match agent {
            true => Ok(None),
            false => Ok(Some(Number::project(self.number(Kind::Session, id)?))),
        }
    }

    /// Issue session `id` the agent `handle`'s next number: one past the
    /// highest it ever issued, retired ones included. A session already
    /// numbered keeps its number.
    pub fn number_agent_session(&mut self, handle: &str, id: &str) -> Result<Number> {
        if let Some(number) = self.session(id, true)? {
            return Ok(number);
        }
        let tx = self
            .0
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        let n: i64 = tx.query_row(
            "SELECT COALESCE(MAX(number), 0) + 1 FROM agent_sessions WHERE handle = ?1",
            [handle],
            |row| row.get(0),
        )?;
        tx.execute(
            "INSERT INTO agent_sessions (handle, number, id) VALUES (?1, ?2, ?3)",
            params![handle, n, id],
        )?;
        tx.commit()?;
        Ok(Number::agent(handle, n as u64))
    }

    /// The session `number` was issued to, or `None` for one never issued or
    /// retired.
    pub fn resolve_session(&self, number: &Number) -> Result<Option<String>> {
        let Some(handle) = &number.agent else {
            return self.resolve(Kind::Session, number.n);
        };
        Ok(self
            .0
            .query_row(
                "SELECT id FROM agent_sessions WHERE handle = ?1 AND number = ?2 AND id IS NOT NULL",
                params![handle, i64::try_from(number.n)?],
                |row| row.get(0),
            )
            .optional()?)
    }

    pub fn resolve(&self, kind: Kind, number: u64) -> Result<Option<String>> {
        Ok(self
            .0
            .query_row(
                "SELECT id FROM entries WHERE kind = ?1 AND number = ?2 AND id IS NOT NULL",
                params![kind.key(), i64::try_from(number)?],
                |row| row.get(0),
            )
            .optional()?)
    }

    pub fn rename(&self, kind: Kind, old: &str, new: &str) -> Result<()> {
        self.0.execute(
            "UPDATE entries SET id = ?3 WHERE kind = ?1 AND id = ?2",
            [kind.key(), old, new],
        )?;
        Ok(())
    }

    /// Retain the number as a tombstone so a recreated key gets a fresh one.
    pub fn remove(&self, kind: Kind, id: &str) -> Result<()> {
        self.0.execute(
            "UPDATE entries SET id = NULL WHERE kind = ?1 AND id = ?2",
            [kind.key(), id],
        )?;
        if kind == Kind::Session {
            self.0
                .execute("UPDATE agent_sessions SET id = NULL WHERE id = ?1", [id])?;
        }
        Ok(())
    }
}

pub fn number(project: &Path, kind: Kind, id: &str) -> Result<u64> {
    Registry::open(project)?.number(kind, id)
}

pub fn label(number: Option<u64>, title: &str) -> String {
    match number {
        Some(number) => format!("#{number} {title}"),
        None => title.to_owned(),
    }
}

#[derive(serde::Serialize)]
pub struct Entry {
    pub number: u64,
    pub kind: Kind,
    pub id: String,
    pub title: String,
    pub archived: bool,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub labels: Vec<String>,
    /// For an article's own session, the article's number.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub article: Option<u64>,
}

/// A backend's boards, articles and sessions as entries, in no order.
pub fn catalog(store: &impl Project) -> Result<Vec<Entry>> {
    let mut entries = Vec::new();
    for board in store.boards() {
        entries.push(Entry {
            number: store.number(Kind::Board, &board.id)?,
            title: board.label().to_owned(),
            kind: Kind::Board,
            id: board.id,
            archived: board.archived,
            labels: board.labels,
            article: None,
        });
    }
    for article in store.articles() {
        entries.push(Entry {
            number: store.number(Kind::Article, &article.id)?,
            kind: Kind::Article,
            id: article.id,
            title: article.title,
            archived: article.archived,
            labels: article.labels,
            article: None,
        });
    }
    for canvas in store.canvases() {
        entries.push(Entry {
            number: store.number(Kind::Canvas, &canvas.id)?,
            title: canvas.label().to_owned(),
            kind: Kind::Canvas,
            id: canvas.id.clone(),
            archived: canvas.archived,
            labels: canvas.labels.clone(),
            article: None,
        });
    }
    for design in store.designs() {
        entries.push(Entry {
            number: store.number(Kind::Design, &design.id)?,
            title: design.label().to_owned(),
            kind: Kind::Design,
            id: design.id,
            archived: design.archived,
            labels: design.labels,
            article: None,
        });
    }
    for session in store.sessions() {
        let article = match &session.article {
            Some(article) => Some(store.number(Kind::Article, article)?),
            None => None,
        };
        // A session named through its agent has no number among the entries.
        let Some(Number { agent: None, n }) =
            store.session_number(&session.id, session.identity.is_some())?
        else {
            continue;
        };
        entries.push(Entry {
            number: n,
            kind: Kind::Session,
            title: session.label().to_owned(),
            id: session.id,
            archived: session.closed,
            labels: session.labels,
            article,
        });
    }
    Ok(entries)
}

/// One of [`catalog`]'s entries as a client reads it. `None` for a kind the
/// backend does not hold.
pub fn open(store: &impl Project, entry: &Entry) -> Result<Option<serde_json::Value>> {
    Ok(Some(match entry.kind {
        Kind::Canvas => serde_json::to_value(
            store
                .canvas(&entry.id)
                .ok_or_else(|| anyhow::anyhow!("canvas no longer exists"))?,
        )?,
        Kind::Design => serde_json::to_value(
            store
                .design(&entry.id)
                .ok_or_else(|| anyhow::anyhow!("design no longer exists"))?,
        )?,
        Kind::Article => serde_json::json!({"markdown": store.read_article(&entry.id)?}),
        Kind::Board => serde_json::to_value(
            store
                .board(&entry.id)
                .ok_or_else(|| anyhow::anyhow!("board no longer exists"))?,
        )?,
        Kind::Session => serde_json::to_value(
            store
                .session(&entry.id)
                .ok_or_else(|| anyhow::anyhow!("session no longer exists"))?,
        )?,
        _ => return Ok(None),
    }))
}

/// Discover existing content without creating storage in an empty project:
/// the [`catalog`] of its files, and the tables in its database.
pub fn list(project: &Path) -> Result<Vec<Entry>> {
    let store = fs::Project::new(project);
    let mut entries = catalog(&store)?;
    if store.cydonia().join(fs::DATA).is_file() {
        let connection = data(project)?;
        let mut query = connection.prepare(
            "SELECT name FROM sqlite_master WHERE type = 'table' AND name NOT LIKE 'sqlite_%' AND name NOT IN (?1, ?2, ?3, ?4) ORDER BY name",
        )?;
        let sheets = Data::sheet_keys(&connection)?;
        for id in query.query_map(Data::INTERNAL, |row| row.get::<_, String>(0))? {
            let id = id?;
            if sheets.contains(&id) {
                continue;
            }
            let (title, archived) = connection
                .query_row(
                    "SELECT name, COALESCE(archived, 0) FROM _tables WHERE key = ?1",
                    [&id],
                    |row| Ok((row.get(0)?, row.get(1)?)),
                )
                .unwrap_or_else(|_| (id.clone(), false));
            entries.push(Entry {
                number: store.number(Kind::Table, &id)?,
                kind: Kind::Table,
                id,
                title,
                archived,
                labels: Vec::new(),
                article: None,
            });
        }
    }
    entries.sort_by_key(|entry| entry.number);
    Ok(entries)
}

fn data(project: &Path) -> Result<Connection> {
    let connection = Connection::open_with_flags(
        fs::Project::new(project).cydonia().join(fs::DATA),
        rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY,
    )?;
    connection.busy_timeout(Duration::from_secs(5))?;
    Ok(connection)
}

/// Read the catalog's entry; table previews contain at most 200 rows.
pub fn read(project: &Path, entry: &Entry) -> Result<serde_json::Value> {
    let store = fs::Project::new(project);
    if let Some(value) = open(&store, entry)? {
        return Ok(value);
    }
    Ok(match entry.kind {
        Kind::Table => {
            use rusqlite::types::ValueRef;
            let connection = data(project)?;
            let key = crate::table::quote(&entry.id);
            let total: i64 =
                connection
                    .query_row(&format!("SELECT count(*) FROM {key}"), [], |row| row.get(0))?;
            let mut query = connection.prepare(&format!("SELECT * FROM {key} LIMIT 200"))?;
            let columns: Vec<String> = query
                .column_names()
                .into_iter()
                .map(str::to_owned)
                .collect();
            let rows = query
                .query_map([], |row| {
                    (0..columns.len())
                        .map(|ix| {
                            Ok(match row.get_ref(ix)? {
                                ValueRef::Null => serde_json::Value::Null,
                                ValueRef::Integer(value) => value.into(),
                                ValueRef::Real(value) => serde_json::json!(value),
                                ValueRef::Text(value) => {
                                    String::from_utf8_lossy(value).into_owned().into()
                                }
                                ValueRef::Blob(value) => {
                                    serde_json::json!({"blob_bytes": value.len()})
                                }
                            })
                        })
                        .collect::<rusqlite::Result<Vec<_>>>()
                })?
                .collect::<rusqlite::Result<Vec<_>>>()?;
            serde_json::json!({"key": entry.id, "columns": columns, "rows": rows, "total": total, "limit": 200})
        }
        _ => anyhow::bail!("unknown entry kind {}", entry.kind),
    })
}

//! Stable, project-wide numbers alongside each entry's storage identity.

use crate::{
    article::Article,
    board::Board,
    canvas::Canvas,
    design::Design,
    film::Film,
    kind::Kind,
    project::{Project, fs},
    session::{number::Number, summary::Summary},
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
            );
            CREATE TABLE IF NOT EXISTS former_agent_sessions (
                handle TEXT NOT NULL,
                number INTEGER NOT NULL,
                id TEXT,
                PRIMARY KEY (handle, number)
            );
            CREATE INDEX IF NOT EXISTS former_agent_sessions_id
                ON former_agent_sessions (id)",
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
        let n = next_session(&tx, handle)?;
        tx.execute(
            "INSERT INTO agent_sessions (handle, number, id) VALUES (?1, ?2, ?3)",
            params![handle, n, id],
        )?;
        tx.commit()?;
        Ok(Number::agent(handle, n as u64))
    }

    /// Move session `id` among the agent `handle`'s: under the number it had
    /// there before, else its own where `handle` never issued it, else the
    /// next. The number it leaves still resolves to it, and is never issued
    /// again. A session with no agent number is left as it is.
    pub fn move_agent_session(&mut self, handle: &str, id: &str) -> Result<Option<Number>> {
        let tx = self
            .0
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        let held: Option<(String, i64)> = tx
            .query_row(
                "SELECT handle, number FROM agent_sessions WHERE id = ?1",
                [id],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .optional()?;
        let Some((from, left)) = held else {
            return Ok(None);
        };
        if from == handle {
            return Ok(Some(Number::agent(from, left as u64)));
        }
        let before: Option<i64> = tx
            .query_row(
                "DELETE FROM former_agent_sessions WHERE handle = ?1 AND id = ?2 RETURNING number",
                [handle, id],
                |row| row.get(0),
            )
            .optional()?;
        let issued: bool = tx.query_row(
            "SELECT EXISTS (SELECT 1 FROM agent_sessions WHERE handle = ?1 AND number = ?2)",
            params![handle, left],
            |row| row.get(0),
        )?;
        let n = match before {
            Some(n) => {
                tx.execute(
                    "DELETE FROM agent_sessions WHERE handle = ?1 AND number = ?2",
                    params![handle, n],
                )?;
                n
            }
            None if issued => next_session(&tx, handle)?,
            None => left,
        };
        tx.execute(
            "UPDATE agent_sessions SET handle = ?1, number = ?2 WHERE id = ?3",
            params![handle, n, id],
        )?;
        // Builds up to 0.2.21 read the numbers issued from this table alone.
        tx.execute(
            "INSERT INTO agent_sessions (handle, number, id) VALUES (?1, ?2, NULL)",
            params![from, left],
        )?;
        tx.execute(
            "INSERT INTO former_agent_sessions (handle, number, id) VALUES (?1, ?2, ?3)",
            params![from, left, id],
        )?;
        tx.commit()?;
        Ok(Some(Number::agent(handle, n as u64)))
    }

    /// The numbers session `id` had under other handles.
    pub fn former_sessions(&self, id: &str) -> Result<Vec<Number>> {
        let mut query = self
            .0
            .prepare_cached("SELECT handle, number FROM former_agent_sessions WHERE id = ?1")?;
        let numbers = query
            .query_map([id], |row| {
                Ok(Number::agent(
                    row.get::<_, String>(0)?,
                    row.get::<_, i64>(1)? as u64,
                ))
            })?
            .collect::<rusqlite::Result<_>>()?;
        Ok(numbers)
    }

    /// The session `number` was issued to, by the number it has or one it had,
    /// or `None` for one never issued or retired.
    pub fn resolve_session(&self, number: &Number) -> Result<Option<String>> {
        let Some(handle) = &number.agent else {
            return self.resolve(Kind::Session, number.n);
        };
        Ok(self
            .0
            .query_row(
                "SELECT id FROM agent_sessions
                    WHERE handle = ?1 AND number = ?2 AND id IS NOT NULL
                UNION ALL
                SELECT id FROM former_agent_sessions
                    WHERE handle = ?1 AND number = ?2 AND id IS NOT NULL",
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
            self.0.execute(
                "UPDATE former_agent_sessions SET id = NULL WHERE id = ?1",
                [id],
            )?;
        }
        Ok(())
    }
}

/// One past the highest session number the agent `handle` ever issued, retired
/// and moved ones included.
fn next_session(db: &Connection, handle: &str) -> rusqlite::Result<i64> {
    db.query_row(
        "SELECT COALESCE(MAX(number), 0) + 1 FROM agent_sessions WHERE handle = ?1",
        [handle],
        |row| row.get(0),
    )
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
}

impl Entry {
    fn board(number: u64, board: Board) -> Self {
        Self {
            number,
            title: board.label().to_owned(),
            kind: Kind::Board,
            id: board.id,
            archived: board.archived,
            labels: board.labels,
        }
    }

    fn article(number: u64, article: Article) -> Self {
        Self {
            number,
            kind: Kind::Article,
            id: article.id,
            title: article.title,
            archived: article.archived,
            labels: article.labels,
        }
    }

    fn canvas(number: u64, canvas: Canvas) -> Self {
        Self {
            number,
            title: canvas.label().to_owned(),
            kind: Kind::Canvas,
            id: canvas.id.clone(),
            archived: canvas.archived,
            labels: canvas.labels.clone(),
        }
    }

    fn design(number: u64, design: Design) -> Self {
        Self {
            number,
            title: design.label().to_owned(),
            kind: Kind::Design,
            id: design.id,
            archived: design.archived,
            labels: design.labels,
        }
    }

    fn film(number: u64, film: Film) -> Self {
        Self {
            number,
            title: film.label().to_owned(),
            kind: Kind::Film,
            id: film.id,
            archived: film.archived,
            labels: film.labels,
        }
    }

    fn session(number: u64, session: Summary) -> Self {
        Self {
            number,
            kind: Kind::Session,
            title: session.label().to_owned(),
            id: session.id,
            archived: session.closed,
            labels: session.labels,
        }
    }

    /// The table `id`, as the database behind `connection` names it.
    fn table(number: u64, id: String, connection: &Connection) -> Self {
        let (title, archived) = connection
            .query_row(
                "SELECT name, COALESCE(archived, 0) FROM _tables WHERE key = ?1",
                [&id],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .unwrap_or_else(|_| (id.clone(), false));
        Self {
            number,
            kind: Kind::Table,
            id,
            title,
            archived,
            labels: Vec::new(),
        }
    }
}

/// A backend's boards, articles and sessions as entries, in no order.
pub fn catalog(store: &impl Project) -> Result<Vec<Entry>> {
    let mut entries = Vec::new();
    for board in store.boards() {
        entries.push(Entry::board(store.number(Kind::Board, &board.id)?, board));
    }
    for article in store.articles() {
        entries.push(Entry::article(
            store.number(Kind::Article, &article.id)?,
            article,
        ));
    }
    for canvas in store.canvases() {
        entries.push(Entry::canvas(
            store.number(Kind::Canvas, &canvas.id)?,
            canvas,
        ));
    }
    for design in store.designs() {
        entries.push(Entry::design(
            store.number(Kind::Design, &design.id)?,
            design,
        ));
    }
    for film in store.films() {
        entries.push(Entry::film(store.number(Kind::Film, &film.id)?, film));
    }
    for session in store.sessions() {
        // A session named through its agent has no number among the entries.
        let Some(Number { agent: None, n }) =
            store.session_number(&session.id, session.identity.is_some())?
        else {
            continue;
        };
        entries.push(Entry::session(n, session));
    }
    Ok(entries)
}

/// The entry of [`list`] numbered `number`, reading that entry alone. A number
/// never issued names nothing.
pub fn find(project: &Path, number: u64) -> Result<Option<Entry>> {
    let store = fs::Project::new(project);
    if !store.cydonia().is_dir() {
        return Ok(None);
    }
    for kind in Kind::ALL {
        let Some(id) = store.resolve(kind, number)? else {
            continue;
        };
        return Ok(match kind {
            Kind::Board => store.board(&id).map(|board| Entry::board(number, board)),
            Kind::Article => store
                .article(&id)
                .map(|article| Entry::article(number, article)),
            Kind::Canvas => store
                .canvas(&id)
                .map(|canvas| Entry::canvas(number, canvas)),
            Kind::Design => store
                .design(&id)
                .map(|design| Entry::design(number, design)),
            Kind::Film => store.film(&id).map(|film| Entry::film(number, film)),
            Kind::Session => store
                .session(&id)
                .filter(|record| record.number == Some(Number::project(number)))
                .map(|record| Entry::session(number, Summary::from(&record))),
            Kind::Table => {
                if !store.cydonia().join(fs::DATA).is_file() {
                    return Ok(None);
                }
                let connection = data(project)?;
                let held: bool = connection.query_row(
                    "SELECT EXISTS (SELECT 1 FROM sqlite_master WHERE type = 'table' AND name = ?1)",
                    [&id],
                    |row| row.get(0),
                )?;
                (held && !Data::sheet_keys(&connection)?.contains(&id))
                    .then(|| Entry::table(number, id, &connection))
            }
            Kind::App => None,
        });
    }
    Ok(None)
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
        Kind::Film => serde_json::to_value(
            store
                .film(&entry.id)
                .ok_or_else(|| anyhow::anyhow!("film no longer exists"))?,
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
            entries.push(Entry::table(
                store.number(Kind::Table, &id)?,
                id,
                &connection,
            ));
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

//! The tokens Claude Code and Codex spent in a project's directory, read from
//! the logs they keep of every session run there, whoever started it, through
//! the project's index of them — see [`index`]. Day keys are `YYYY-MM-DD` in
//! the machine's time zone.

mod claude;
mod codex;
mod index;

use anyhow::Result;
use artifact::project::fs;
use chrono::{Duration, NaiveDate};
use index::Index;
use protocol::project::{Spend, Tokens, Usage};
use skills::Harness;
use std::{
    collections::HashMap,
    path::{Path, PathBuf},
    time::SystemTime,
};

/// Where the agents keep their logs.
pub struct Logs {
    /// Claude Code's `projects` directory.
    pub claude: Option<PathBuf>,
    /// Codex's `sessions` directory.
    pub codex: Option<PathBuf>,
}

impl Logs {
    /// Under each agent's [`Harness::home`].
    pub fn local() -> Self {
        Self {
            claude: Harness::Claude.home().map(|dir| dir.join("projects")),
            codex: Harness::Codex.home().map(|dir| dir.join("sessions")),
        }
    }

    /// Blocking: the Codex thread begun in `cwd` at `since` or after, the
    /// earliest not among `taken`.
    pub fn codex_thread(&self, cwd: &Path, since: SystemTime, taken: &[&str]) -> Option<String> {
        codex::thread_since(self.codex.as_deref()?, cwd, since, taken)
    }

    /// Blocking: index what the logs have had appended since `project`'s
    /// index last read them.
    pub fn index(&self, project: &fs::Project) -> Result<()> {
        Index::open(project)?.refresh(self)
    }
}

/// Blocking: the `days` up to `today` and the tokens spent on them, from the
/// projects' indexes as they stand. Reads no log.
pub fn read(projects: &[fs::Project], days: u32, today: NaiveDate) -> Result<Usage> {
    let days = dates(days.max(1), today);
    let mut by: HashMap<(String, String), Tokens> = HashMap::new();
    for project in projects {
        for (day, model, tokens) in Index::open(project)?.spend(&days[0])? {
            *by.entry((day, model)).or_default() += tokens;
        }
    }
    let mut spend: Vec<Spend> = by
        .into_iter()
        .map(|((day, model), tokens)| Spend { day, model, tokens })
        .collect();
    spend.sort_by(|a, b| (&a.day, &a.model).cmp(&(&b.day, &b.model)));
    Ok(Usage { days, spend })
}

/// The keys of the `count` days up to `today`, oldest first, today last.
pub fn dates(count: u32, today: NaiveDate) -> Vec<String> {
    (0..count)
        .rev()
        .map(|back| {
            (today - Duration::days(i64::from(back)))
                .format("%Y-%m-%d")
                .to_string()
        })
        .collect()
}

/// The key of the local day a Unix time in seconds falls on.
pub fn local_day(secs: i64) -> Option<String> {
    use chrono::TimeZone as _;
    chrono::Local
        .timestamp_opt(secs, 0)
        .single()
        .map(|at| at.format("%Y-%m-%d").to_string())
}

/// One model request, as an agent's log has it.
struct Request {
    at: chrono::DateTime<chrono::Utc>,
    model: String,
    tokens: Tokens,
}

/// A path as compared with the directory an agent logs: symlinks resolved.
fn settled(path: &Path) -> PathBuf {
    path.canonicalize().unwrap_or_else(|_| path.to_path_buf())
}

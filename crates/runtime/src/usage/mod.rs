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
use cydonia_acp::agents::program::Program;
use index::Index;
use protocol::project::{Spend, Tokens, Usage};
use skills::Harness;
use std::{
    collections::{BTreeMap, HashMap},
    path::{Path, PathBuf},
    time::SystemTime,
};

/// The variable naming Claude Code's home.
const CLAUDE_HOME: &str = "CLAUDE_CONFIG_DIR";
/// The variable naming Grok's home.
const GROK_HOME: &str = "GROK_HOME";

/// Where the agents keep their logs.
pub struct Logs {
    /// Claude Code's `projects` directory.
    pub claude: Option<PathBuf>,
    /// Codex's `sessions` directory.
    pub codex: Option<PathBuf>,
    /// Grok's home.
    pub grok: Option<PathBuf>,
}

impl Logs {
    /// Under each agent's [`Harness::home`].
    pub fn local() -> Self {
        Self {
            claude: Harness::Claude.home().map(|dir| dir.join("projects")),
            codex: Harness::Codex.home().map(|dir| dir.join("sessions")),
            grok: Harness::Grok.home(),
        }
    }

    /// [`Self::local`], for a process given `env` over this one's.
    pub fn of(env: &BTreeMap<String, String>) -> Self {
        let mut logs = Self::local();
        if let Some(dir) = env.get(CLAUDE_HOME) {
            logs.claude = Some(Path::new(dir).join("projects"));
        }
        if let Some(dir) = env.get(GROK_HOME) {
            logs.grok = Some(PathBuf::from(dir));
        }
        logs
    }

    /// Blocking: the threads begun in Codex's terminal interface in `cwd` at
    /// `since` or after, but for those in `taken`.
    pub fn codex_threads(&self, cwd: &Path, since: SystemTime, taken: &[&str]) -> Vec<String> {
        match self.codex.as_deref() {
            Some(sessions) => codex::threads_since(sessions, cwd, since, taken),
            None => Vec::new(),
        }
    }

    /// Blocking: whether `program` has yet to write session `id` down. Such a
    /// session cannot be resumed, and one written cannot be started under its
    /// id again. `false` for a program whose sessions are not looked for.
    pub fn unwritten(&self, program: Program, id: &str) -> bool {
        match program {
            Program::Claude => !self.claude_wrote(id),
            Program::Grok => !self.grok_wrote(id),
            _ => false,
        }
    }

    /// Whether Grok holds session `id`: in `agent-host/sessions/<id>` where its
    /// background service keeps it, else in `sessions/<directory>/<id>`.
    fn grok_wrote(&self, id: &str) -> bool {
        let Some(home) = &self.grok else {
            return false;
        };
        home.join("agent-host/sessions").join(id).is_dir()
            || home.join("sessions").read_dir().is_ok_and(|folders| {
                folders
                    .flatten()
                    .any(|folder| folder.path().join(id).is_dir())
            })
    }

    /// Whether Claude Code has written session `id` down, which it
    /// does at the session's first prompt.
    fn claude_wrote(&self, id: &str) -> bool {
        let Some(folders) = self.claude.as_deref().and_then(|dir| dir.read_dir().ok()) else {
            return false;
        };
        let log = format!("{id}.jsonl");
        folders
            .flatten()
            .any(|folder| folder.path().join(&log).is_file())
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

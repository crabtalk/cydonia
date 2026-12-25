//! The hook Antigravity runs before each of its turns, which hands a terminal
//! run's conversation id to Cydonia: `agy` takes no id to start one on.

use serde_json::{Value, json};
use skills::Harness;
use std::{io, path::PathBuf};

/// The variable naming the file a run's hook writes its conversation id to.
pub const CONVERSATION_VARIABLE: &str = "CYDONIA_ANTIGRAVITY_CONVERSATION";
/// Cydonia's entry in `hooks.json`, written whole on every install.
const HOOKS_ENTRY: &str = "cydonia";
const HOOKS_FILE: &str = "hooks.json";
const SCRIPT_FILE: &str = "hooks/cydonia-conversation.sh";
/// Antigravity's hook event that carries `conversationId`.
const EVENT: &str = "PreInvocation";
const TIMEOUT_SECONDS: u64 = 10;
/// Antigravity reads a JSON object from a hook's stdout.
const SCRIPT: &str = r#"#!/bin/sh
# Installed by Cydonia, and written again each time it starts an Antigravity run.
# Writes the conversation id Antigravity hands this hook to the file
# $CYDONIA_ANTIGRAVITY_CONVERSATION names.
if [ -n "${CYDONIA_ANTIGRAVITY_CONVERSATION:-}" ]; then
  id=$(tr -d '\n' | sed -n 's/.*"conversationId"[[:space:]]*:[[:space:]]*"\([^"]*\)".*/\1/p')
  if [ -n "$id" ]; then
    printf '%s' "$id" > "$CYDONIA_ANTIGRAVITY_CONVERSATION"
  fi
fi
printf '{}\n'
"#;

/// Antigravity's configuration directory, where it reads `hooks.json`.
pub struct Hooks(pub PathBuf);

impl Hooks {
    /// `config` under `$GEMINI_CLI_HOME/.gemini` or `~/.gemini`.
    pub fn local() -> Option<Self> {
        Harness::Antigravity
            .home()
            .map(|home| Self(home.join("config")))
    }

    /// Write Cydonia's hook script and its entry in `hooks.json`, keeping every
    /// other entry there. A `hooks.json` that is not a JSON object is left as
    /// it is, and refused.
    pub fn install(&self) -> io::Result<()> {
        let script = self.0.join(SCRIPT_FILE);
        if std::fs::read_to_string(&script).ok().as_deref() != Some(SCRIPT) {
            artifact::fs::save(&script, SCRIPT)?;
        }
        let path = self.0.join(HOOKS_FILE);
        let mut hooks = match std::fs::read_to_string(&path) {
            Ok(body) => serde_json::from_str::<Value>(&body).map_err(io::Error::other)?,
            Err(error) if error.kind() == io::ErrorKind::NotFound => json!({}),
            Err(error) => return Err(error),
        };
        let Some(entries) = hooks.as_object_mut() else {
            return Err(io::Error::other(format!(
                "{} is not a JSON object",
                path.display()
            )));
        };
        let entry = json!({
            (EVENT): [{
                "type": "command",
                "command": format!("sh '{}'", script.display().to_string().replace('\'', r"'\''")),
                "timeout": TIMEOUT_SECONDS,
            }]
        });
        if entries.get(HOOKS_ENTRY) == Some(&entry) {
            return Ok(());
        }
        entries.insert(HOOKS_ENTRY.to_owned(), entry);
        artifact::fs::save(&path, serde_json::to_string_pretty(&hooks)?)
    }
}

/// The file the hook writes terminal run `record`'s conversation id to.
pub struct Conversation(pub PathBuf);

impl Conversation {
    /// Under Cydonia's data directory, by the run's record. Its directory is
    /// made: the hook writes the file and nothing more.
    pub fn of(record: &str) -> Option<Self> {
        let dir = crate::config::data_dir().ok()?.join("antigravity");
        std::fs::create_dir_all(&dir).ok()?;
        Some(Self(dir.join(record)))
    }

    /// The id the hook wrote, once it has.
    pub fn read(&self) -> Option<String> {
        let id = std::fs::read_to_string(&self.0).ok()?;
        let id = id.trim();
        (!id.is_empty()).then(|| id.to_owned())
    }

    pub fn forget(&self) {
        let _ = std::fs::remove_file(&self.0);
    }
}

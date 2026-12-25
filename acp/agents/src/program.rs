use std::path::Path;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Program {
    Claude,
    Codex,
    Gemini,
    Cursor,
    OpenCode,
    Pi,
    Antigravity,
    Grok,
}

impl Program {
    pub const ALL: [Self; 8] = [
        Self::Claude,
        Self::Codex,
        Self::Gemini,
        Self::Cursor,
        Self::OpenCode,
        Self::Pi,
        Self::Antigravity,
        Self::Grok,
    ];

    /// The programs Cydonia supports, in the order they are offered. The
    /// others in [`Self::ALL`] are recognized where they are installed.
    pub const SUPPORTED: [Self; 6] = [
        Self::Claude,
        Self::Codex,
        Self::Antigravity,
        Self::Grok,
        Self::Pi,
        Self::OpenCode,
    ];

    /// Its command names, the one its own installer puts on the `PATH` first.
    /// The registry's build of Antigravity is `agy` under the name
    /// `antigravity`.
    pub fn commands(self) -> &'static [&'static str] {
        match self {
            Self::Claude => &["claude"],
            Self::Codex => &["codex"],
            Self::Gemini => &["gemini"],
            Self::Cursor => &["agent", "cursor-agent"],
            Self::OpenCode => &["opencode"],
            Self::Pi => &["pi"],
            Self::Antigravity => &["agy", "antigravity"],
            Self::Grok => &["grok"],
        }
    }

    pub fn recognizes_command(self, command: &Path) -> bool {
        command
            .file_stem()
            .and_then(|name| name.to_str())
            .is_some_and(|command| self.commands().contains(&command))
    }

    /// What the program is called.
    pub fn title(self) -> &'static str {
        match self {
            Self::Claude => "Claude",
            Self::Codex => "Codex",
            Self::Gemini => "Gemini",
            Self::Cursor => "Cursor",
            Self::OpenCode => "OpenCode",
            Self::Pi => "Pi",
            Self::Antigravity => "Antigravity",
            Self::Grok => "Grok",
        }
    }

    /// The program's own command and the arguments that make it speak ACP,
    /// for one whose own CLI does. `None` for one reached through a separate
    /// adapter, which its CLI on the `PATH` cannot stand in for.
    pub fn native(self) -> Option<(&'static str, &'static [&'static str])> {
        match self {
            Self::OpenCode => Some(("opencode", &["acp"])),
            Self::Cursor => Some(("cursor-agent", &["acp"])),
            Self::Gemini => Some(("gemini", &["--acp"])),
            Self::Antigravity => Some(("agy", &["acp"])),
            Self::Grok => Some(("grok", &["agent", "stdio"])),
            Self::Claude | Self::Codex | Self::Pi => None,
        }
    }

    /// Where the program's own ACP command is on the `PATH`, for one whose
    /// own CLI speaks ACP.
    #[cfg(feature = "install")]
    pub fn on_path(self) -> Option<std::path::PathBuf> {
        which::which(self.native()?.0).ok()
    }

    /// The registry entries that are the program, the current one first.
    pub fn registry_ids(self) -> &'static [&'static str] {
        match self {
            Self::Claude => &["claude-acp"],
            Self::Codex => &["codex-acp"],
            Self::Gemini => &["gemini"],
            Self::Cursor => &["cursor"],
            Self::OpenCode => &["opencode", "opencode-v2"],
            Self::Pi => &["pi-acp"],
            Self::Antigravity => &["antigravity-acp"],
            Self::Grok => &["grok-build"],
        }
    }

    pub fn package(self) -> Option<&'static str> {
        match self {
            Self::Claude => Some("@agentclientprotocol/claude-agent-acp"),
            Self::Codex => Some("@agentclientprotocol/codex-acp"),
            Self::Gemini => Some("@google/gemini-cli"),
            Self::Pi => Some("pi-acp"),
            Self::Grok => Some("@xai-official/grok"),
            Self::Cursor | Self::OpenCode | Self::Antigravity => None,
        }
    }
}

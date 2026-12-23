//! What the binary is run as, by its arguments: one command per file.

use cupola::client::session::Mode;
use std::{ffi::OsString, fmt, process::ExitCode};

#[cfg(unix)]
pub mod daemon;
#[cfg(unix)]
pub mod proxy;
pub mod version;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Command {
    /// `version`: prints [`crate::VERSION`].
    Version,
    /// `proxy start` or `proxy reconnect`: bridges stdio to the daemon.
    Proxy(Mode),
    /// `daemon`: holds the machine until accepting a connection fails.
    Daemon,
}

impl Command {
    /// The command `args` name, the program's own name not among them.
    pub fn parse(args: impl IntoIterator<Item = OsString>) -> Option<Self> {
        let args: Vec<OsString> = args.into_iter().collect();
        let args: Vec<&str> = args.iter().map(|arg| arg.to_str()).collect::<Option<_>>()?;
        match args.as_slice() {
            ["version"] => Some(Self::Version),
            ["proxy", "start"] => Some(Self::Proxy(Mode::Start)),
            ["proxy", "reconnect"] => Some(Self::Proxy(Mode::Reconnect)),
            ["daemon"] => Some(Self::Daemon),
            _ => None,
        }
    }

    /// The arguments [`Command::parse`] reads as this command.
    pub fn args(self) -> Vec<OsString> {
        let args: &[&str] = match self {
            Self::Version => &["version"],
            Self::Proxy(Mode::Start) => &["proxy", "start"],
            Self::Proxy(Mode::Reconnect) => &["proxy", "reconnect"],
            Self::Daemon => &["daemon"],
        };
        args.iter().map(OsString::from).collect()
    }

    #[cfg(unix)]
    pub fn run(self) -> ExitCode {
        let home = std::env::var_os("HOME").map(std::path::PathBuf::from);
        let at =
            cupola::server::daemon::Daemon::at(home.unwrap_or_default().join(crate::STATE_DIR));
        match self {
            Self::Version => version::run(),
            Self::Proxy(mode) => match proxy::run(mode, &at) {
                Ok(()) => ExitCode::SUCCESS,
                Err(error) => Self::failed(&error, error.exit_code()),
            },
            Self::Daemon => match daemon::run(&at) {
                Ok(()) => ExitCode::SUCCESS,
                Err(error) => Self::failed(&format!("{error:#}"), 1),
            },
        }
    }

    #[cfg(not(unix))]
    pub fn run(self) -> ExitCode {
        match self {
            Self::Version => version::run(),
            Self::Proxy(_) | Self::Daemon => {
                Self::failed(&format!("{self:?} runs on Unix only"), 1)
            }
        }
    }

    fn failed(error: &dyn fmt::Display, code: i32) -> ExitCode {
        eprintln!("{}: {error}", crate::NAME);
        ExitCode::from(u8::try_from(code).unwrap_or(1))
    }
}

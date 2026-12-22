use crate::cmd::Command;
use cupola::{
    client::session::Mode,
    server::{
        daemon::Daemon,
        proxy::{Error, Launch},
    },
};
use std::io;

/// Bridges stdio to `daemon`: the one running for [`Mode::Reconnect`], one
/// started afresh from this binary for [`Mode::Start`].
pub fn run(mode: Mode, daemon: &Daemon) -> Result<(), Error> {
    let launch = match mode {
        Mode::Reconnect => Launch::Reconnect,
        Mode::Start => {
            let mut command = std::process::Command::new(std::env::current_exe()?);
            command.args(Command::Daemon.args());
            Launch::Start(command)
        }
    };
    daemon.proxy(launch, io::stdin(), io::stdout())
}

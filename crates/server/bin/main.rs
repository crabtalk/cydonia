use cydonia_server::{NAME, cmd::Command};
use std::process::ExitCode;

fn main() -> ExitCode {
    let Some(command) = Command::parse(std::env::args_os().skip(1)) else {
        eprintln!("usage: {NAME} version | proxy start | proxy reconnect | daemon");
        return ExitCode::FAILURE;
    };
    command.run()
}

use crate::VERSION;
use std::process::ExitCode;

pub fn run() -> ExitCode {
    println!("{VERSION}");
    ExitCode::SUCCESS
}

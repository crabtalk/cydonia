//! cydonia-server: one machine's [`runtime::Runtime`], answering
//! `cydonia-protocol`'s services over Cupola and serving the MCP tools to the
//! agents it runs. It has no GPUI dependency.
//!
//! The binary is run as one [`cmd::Command`]: ssh, or the desktop on its own
//! machine, runs a proxy; the proxy starts or reaches the daemon; the daemon
//! holds the [`machine::Machine`]. [`delegate::Delegate`] is what a client
//! hands Cupola to install and reach it, and [`remote::Remote`] what it holds
//! of the machine once it does.

/// The binary's file name.
pub const NAME: &str = "cydonia-server";

/// What `version` prints.
pub const VERSION: &str = env!("CARGO_PKG_VERSION");

/// The daemon's state directory, relative to `$HOME`, or to the directory the
/// server is run in where `$HOME` is unset.
pub const STATE_DIR: &str = ".cupola/cydonia-server";

pub mod cmd;
#[cfg(unix)]
pub mod delegate;
pub mod machine;
#[cfg(unix)]
pub mod release;
pub mod remote;
mod tools;
mod windows;

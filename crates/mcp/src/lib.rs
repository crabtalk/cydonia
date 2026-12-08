//! The MCP server cydonia answers as: the tools an agent works a project
//! through.
//!
//! What carried a call is not a tool's business. [`Server::handle`] takes a
//! request that is already decoded and answers one, so the HTTP door hands it
//! a parsed body and the ACP tunnel hands it params that were never framed at
//! all — and neither of them is named in here.
//!
//! Nothing here holds a project. One server answers for the whole app, and
//! which directory a call is about is an argument on the call — so there is no
//! registry of what is open, and a tool reaches a project the app never opened
//! the same way it reaches one it did.

pub mod context;
pub mod http;
pub mod proto;
pub mod rail;
mod resources;
mod server;
mod tasks;
#[cfg(feature = "test-support")]
pub mod testing;
pub mod tool;
pub mod tools;

pub use server::*;

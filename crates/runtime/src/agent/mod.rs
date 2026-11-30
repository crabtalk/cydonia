//! The agents this machine runs: how a session reaches one ([`acp`]), the MCP
//! servers they are offered ([`mcp`]) and the one this app answers as
//! ([`serve`]).

pub mod acp;
pub mod context;
pub mod mcp;
pub mod path;
pub mod serve;

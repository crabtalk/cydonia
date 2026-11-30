//! The artifacts cydonia keeps: the articles, boards, spaces, sessions,
//! tables and canvases a project holds, as shapes rather than as files.
//!
//! One module per kind.
//! [`project`] is the odd one out and is meant to be: it is what holds the
//! others and hands them over, not one more beside them.
//!
//! A [`space`] is the one that holds no content of its own: it arranges the
//! others, naming them by the numbers [`entry`] gives them.
//!
//! The filesystem is one backend for these and not the definition of them. A
//! board is a board whether it was read out of `.cydonia/boards/` or handed
//! over a connection, which is what lets the app-level MCP server answer with
//! the same types the app draws — and what lets anything outside cydonia read
//! a project without linking the app.
//!
//! Nothing here reaches for gpui, and that is the rule the crate exists to
//! hold: a shape a client reads must not carry anything about a window.

#[cfg(feature = "store")]
pub mod app;
pub mod archive;
#[cfg(feature = "store")]
pub mod article;
#[cfg(feature = "store")]
pub mod backup;
#[cfg(feature = "store")]
pub mod board;
#[cfg(feature = "store")]
pub mod canvas;
#[cfg(feature = "store")]
pub mod comment;
#[cfg(feature = "store")]
pub mod design;
#[cfg(feature = "store")]
pub mod document;
#[cfg(feature = "store")]
pub mod entry;
pub mod error;
#[cfg(feature = "store")]
pub mod fs;
pub mod id;
pub mod kind;
pub mod label;
#[cfg(feature = "store")]
pub mod project;
pub mod reference;
#[cfg(feature = "store")]
pub mod search;
pub mod session;
#[cfg(feature = "store")]
pub mod space;
pub mod stamp;
#[cfg(feature = "store")]
pub mod table;
pub mod text;
pub mod web;

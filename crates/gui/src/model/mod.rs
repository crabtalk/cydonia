//! What the app is: the projects that are open, the sessions running in them,
//! the boards and articles beside them, and the files all of that is restored
//! from.

pub mod article;
pub mod canvas;
pub mod capped;
pub mod cover;
pub mod disk;
pub mod file;
pub mod file_url;
pub mod git;
pub mod host;
pub mod http;
pub mod language;
pub mod link;
#[cfg(unix)]
pub mod machines;
pub mod media;
pub mod migrate;
pub mod mirror;
#[cfg(any(target_os = "macos", windows))]
pub mod movie;
pub mod notify;
pub mod pages;
pub mod previews;
pub mod prices;
pub mod project;
pub mod served;
pub mod session;
pub mod settings;
pub mod skills;
pub mod spaces;
pub mod state;
pub mod statistics;
pub mod table;
pub mod update;
pub mod version;
pub mod watch;
pub mod workspace;

pub mod fonts;
pub mod palette;
pub mod terminal;
pub mod themes;
pub mod typography;

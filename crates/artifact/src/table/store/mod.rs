use std::path::PathBuf;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Home {
    Project(PathBuf),
    App(PathBuf),
}

mod sqlite;
pub use sqlite::Data;

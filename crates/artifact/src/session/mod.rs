//! A session, as the project keeps it: the record it is filed as, and the
//! transcript inside it.
//!
//! Split because they are read at different times. A sidebar lists every
//! session's [`summary`] and shows none of their [`chat`]; the pane that opens
//! one reads its [`record`].

pub mod chat;
#[cfg(feature = "store")]
pub mod index;
pub mod mode;
pub mod number;
pub mod record;
pub mod summary;

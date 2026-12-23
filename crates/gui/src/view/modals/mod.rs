//! What goes over the window on its
//! [`ModalLayer`](crate::view::window::modal::ModalLayer), raised from more
//! than one screen.

pub mod agent;
pub mod confirm;
#[cfg(unix)]
pub mod connect;
#[cfg(unix)]
pub mod disconnected;
pub mod error;
pub mod install_app;
pub mod new_board;
pub mod no_agent;
pub mod palette;
#[cfg(unix)]
pub mod servers;
pub mod session_mode;
pub mod team;
pub mod whats_new;

//! What goes over the window on its
//! [`ModalLayer`](crate::view::window::modal::ModalLayer), raised from more
//! than one screen.

pub mod agent;
#[cfg(unix)]
pub mod askpass;
pub mod confirm;
pub mod error;
pub mod install_app;
pub mod new_board;
#[cfg(unix)]
pub mod new_machine;
pub mod no_agent;
pub mod palette;
#[cfg(unix)]
pub mod remote_folder;
pub mod team;
pub mod whats_new;

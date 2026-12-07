//! The MCP tools this machine serves to the agents it runs, over the
//! projects of its agent identities.

use crate::machine::Machine;
use protocol::projects::Handler as _;
use runtime::identity::{Shelf, Store as _};

impl Machine {
    /// Open the workspace of every identity kept when this is called, and
    /// serve the tools from the runtime as this machine's `settings.toml`
    /// says. With no window attached, what only a window can do is refused.
    pub fn serve_tools(&self) {
        let identities = Shelf::all();
        self.with(|runtime| {
            runtime.serve_tools();
            for identity in identities {
                runtime.open_project(identity.workspace);
            }
        });
    }
}

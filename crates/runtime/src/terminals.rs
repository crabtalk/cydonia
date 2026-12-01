//! Terminal runs: started through the `terminals` service of a window, as the
//! session's agent identity says.

use crate::{
    Runtime,
    agent::{acp, serve},
    identity::{Identity, Shelf, Store as _, launch::Launch as _},
};
use protocol::{agent::Interactive, choices::Choices, sessions::Handler as _, terminals};

impl Runtime {
    /// Ask a window to run terminal session `id`, seeded with `seed`. Nothing
    /// is asked for a session without an agent identity; one no window runs
    /// is unreachable.
    pub(crate) fn start_terminal(&mut self, id: u64, seed: Option<String>) {
        let Some(identity) = self
            .session(id)
            .and_then(|state| state.identity.clone())
            .and_then(|identity| Shelf::all().into_iter().find(|held| held.id == identity))
        else {
            return;
        };
        let launch = self.terminal_launch(id, &identity, seed);
        let asked = self
            .windows
            .call::<terminals::Service>(terminals::Request::start {
                session: id,
                launch,
            });
        match asked {
            Ok(asked) => drop(acp::runtime().spawn(asked)),
            Err(refused) => {
                self.notice(id, true, refused);
                self.terminal(id, true);
            }
        }
    }

    /// How session `id` runs in a terminal as `identity`, with `seed` as its
    /// first prompt.
    fn terminal_launch(
        &self,
        id: u64,
        identity: &Identity,
        seed: Option<String>,
    ) -> Option<Interactive> {
        let state = self.session(id)?;
        let offers = self
            .offers
            .get(&state.cwd, &state.entry)
            .with(&identity.choices);
        let choices = match offers.config.is_empty() {
            true => identity.choices.clone(),
            false => Choices::capture(offers.modes.as_ref(), &offers.config),
        };
        let mut launch = Interactive::resolve(&state.entry, &choices, identity.terminal.as_ref())?;
        if let (Some(program), Some(url)) = (state.entry.program(), serve::url()) {
            launch.attach_mcp(program, &url, &state.cwd);
        }
        if let Some(seed) = seed.filter(|seed| !seed.is_empty()) {
            launch.prompt(state.entry.program(), seed);
        }
        Some(launch)
    }
}

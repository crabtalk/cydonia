//! Terminal runs: started through the `terminals` service of a window, as the
//! session's agent identity says.

use crate::{
    Runtime,
    agent::{acp, serve},
    identity::{
        Identity, Shelf, Store as _,
        launch::{self, Launch as _},
    },
    usage,
};
use artifact::session::mode::Mode;
use cydonia_acp::agents::program::Program;
use protocol::{
    agent::Interactive, choices::Choices, session::Event, sessions::Handler as _, terminals,
};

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
        // The session a new run starts is ours to name, where its CLI takes
        // a name.
        let fresh = self
            .session(id)
            .filter(|state| state.agent_session.is_none())
            .and_then(|state| state.entry.program())
            .and_then(|program| Some((program, launch::new_session(program)?)));
        let launch = self.terminal_launch(id, &identity, seed, fresh.as_ref());
        if let (Some(_), Some((_, agent_session))) = (&launch, fresh) {
            self.emit(id, Event::Attached(agent_session));
            self.flush(id);
        }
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

    /// How session `id` runs in a terminal as `identity`, on the new session
    /// `fresh` names where it names one, with `seed` as its first prompt.
    fn terminal_launch(
        &self,
        id: u64,
        identity: &Identity,
        seed: Option<String>,
        fresh: Option<&(Program, String)>,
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
        if let Some((program, agent_session)) = fresh {
            launch.start_session(*program, agent_session);
        }
        if let Some(seed) = seed.filter(|seed| !seed.is_empty()) {
            launch.prompt(state.entry.program(), seed);
        }
        Some(launch)
    }

    /// Attach Codex terminal run `id` to the thread Codex began for it, where
    /// it has none yet: Codex takes no id to start one on, and writes the
    /// thread down once it is under way.
    pub(crate) fn find_codex_thread(&mut self, id: u64) {
        let Some(state) = self.session(id).filter(|state| {
            state.mode == Mode::Terminal
                && state.agent_session.is_none()
                && state.entry.program() == Some(Program::Codex)
        }) else {
            return;
        };
        let taken: Vec<&str> = self
            .sessions
            .values()
            .filter_map(|held| held.state.agent_session.as_deref())
            .collect();
        let Some(thread) = usage::Logs::local().codex_thread(&state.cwd, state.updated, &taken)
        else {
            return;
        };
        self.emit(id, Event::Attached(thread));
    }
}

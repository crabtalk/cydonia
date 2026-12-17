//! Terminal runs: started through the `terminals` service of a window, as the
//! session's agent identity says.

use crate::{
    Runtime,
    agent::{acp, serve},
    identity::{
        Identity, Shelf, Store as _,
        antigravity::{self, Conversation, Hooks},
        launch::{self, Launch as _},
    },
    usage,
};
use artifact::session::mode::Mode;
use cydonia_acp::agents::program::Program;
use protocol::{
    agent::Interactive, choices::Choices, session::Event, sessions::Handler as _, terminals,
};

/// The agent session a terminal run is on.
enum On {
    /// One it starts, under this id.
    New(Program, String),
    /// The one it ran on before.
    Again(Program, String),
}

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
        // A run on an agent session goes on with it; the session a new run
        // starts is ours to name, where its CLI takes a name.
        let on = self.session(id).and_then(|state| {
            let program = state.entry.program()?;
            Some(match &state.agent_session {
                Some(agent_session) => On::Again(program, agent_session.clone()),
                None => On::New(program, launch::new_session(program)?),
            })
        });
        let launch = self.terminal_launch(id, &identity, seed, on.as_ref());
        if let (Some(_), Some(On::New(_, agent_session))) = (&launch, on) {
            self.emit(id, Event::Attached(agent_session));
            self.flush(id);
        }
        self.emit(id, Event::Connecting);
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

    /// How session `id` runs in a terminal as `identity`, on the agent
    /// session `on` names, with `seed` as its first prompt.
    fn terminal_launch(
        &self,
        id: u64,
        identity: &Identity,
        seed: Option<String>,
        on: Option<&On>,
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
        match on {
            Some(On::New(program, agent_session)) => launch.start_session(*program, agent_session),
            Some(On::Again(program, agent_session)) => {
                launch.resume_session(*program, agent_session)
            }
            None => {}
        }
        if state.agent_session.is_none()
            && state.entry.program() == Some(Program::Antigravity)
            && let Some(conversation) = state.record.as_deref().and_then(Conversation::of)
            && Hooks::local().is_some_and(|hooks| hooks.install().is_ok())
        {
            launch.env.insert(
                antigravity::CONVERSATION_VARIABLE.to_owned(),
                conversation.0.display().to_string(),
            );
        }
        if let Some(seed) = seed.filter(|seed| !seed.is_empty()) {
            launch.prompt(state.entry.program(), seed);
        }
        Some(launch)
    }

    /// Attach terminal run `id` to the agent session its agent began for it,
    /// where it has none yet and its CLI took no id to begin one on: a Codex
    /// thread once Codex has written it down, an Antigravity conversation once
    /// Cydonia's hook has reported it.
    pub(crate) fn find_agent_session(&mut self, id: u64) {
        let Some(state) = self
            .session(id)
            .filter(|state| state.mode == Mode::Terminal && state.agent_session.is_none())
        else {
            return;
        };
        let found = match state.entry.program() {
            Some(Program::Codex) => {
                let taken: Vec<&str> = self
                    .sessions
                    .values()
                    .filter_map(|held| held.state.agent_session.as_deref())
                    .collect();
                usage::Logs::local().codex_thread(&state.cwd, state.updated, &taken)
            }
            Some(Program::Antigravity) => state
                .record
                .as_deref()
                .and_then(Conversation::of)
                .and_then(|conversation| {
                    let found = conversation.read();
                    if found.is_some() {
                        conversation.forget();
                    }
                    found
                }),
            _ => None,
        };
        if let Some(found) = found {
            self.emit(id, Event::Attached(found));
        }
    }
}

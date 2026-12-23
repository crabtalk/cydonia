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
    sessions::{Held, Inbound, Input, Run, Starter},
    usage::Logs,
    windows::Controller,
};
use artifact::session::mode::Mode;
use cydonia_acp::agents::program::Program;
use protocol::{
    agent::Interactive,
    choices::Choices,
    session::{Event, Standing, Started},
    sessions::Handler as _,
    terminals,
};
use std::time::SystemTime;

/// The agent session a terminal run is on.
enum On {
    /// One it starts, under this id.
    New(Program, String),
    /// The one it ran on before.
    Again(Program, String),
    /// One picked in the agent's own list.
    Picked(Program),
}

/// A terminal run's process, as the runtime knows of it: it runs in the
/// window behind `host`.
pub(crate) struct Terminal {
    host: Controller,
    began: SystemTime,
    /// Whether the title the agent last set carried its mark of work in
    /// progress.
    working: bool,
    /// Answered when the window says whether the process started.
    pub(crate) starter: Option<Starter>,
}

impl Terminal {
    fn new(host: Controller) -> Self {
        Self {
            host,
            began: SystemTime::now(),
            working: false,
            starter: None,
        }
    }
}

impl Drop for Terminal {
    fn drop(&mut self) {
        if let Some(starter) = self.starter.take() {
            let _ = starter.send(Err("the terminal run did not start".to_owned()));
        }
    }
}

impl Runtime {
    /// Ask a window to run terminal session `id`, seeded with `seed`; `pick`
    /// has the agent offer its own sessions where it can. A session without
    /// an agent identity, or that no window runs, is unreachable.
    pub(crate) fn start_terminal(&mut self, id: u64, seed: Option<String>, pick: bool) {
        let Some(identity) = self
            .session(id)
            .and_then(|state| state.identity.clone())
            .and_then(|identity| Shelf::all().into_iter().find(|held| held.id == identity))
        else {
            self.emit(id, Event::Unreachable);
            return;
        };
        // A run on an agent session goes on with it; the session a new run
        // starts is ours to name, where its CLI takes a name.
        let on = self.session(id).and_then(|state| {
            let program = state.entry.program()?;
            Some(match &state.agent_session {
                Some(agent_session) => On::Again(program, agent_session.clone()),
                None if pick => On::Picked(program),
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
            .call_on::<terminals::Service>(terminals::Request::start {
                session: id,
                launch,
            });
        let (host, asked) = match asked {
            Ok(asked) => asked,
            Err(refused) => {
                self.notice(id, true, refused);
                self.emit(id, Event::Unreachable);
                return;
            }
        };
        let (sender, wake) = (self.sender.clone(), self.wake.clone());
        let Some(held) = self.held(id) else {
            return;
        };
        held.stop();
        held.run = Some(Run::Terminal(Terminal::new(host)));
        let generation = held.generation;
        acp::runtime().spawn(async move {
            if let Err(error) = asked.await {
                let _ = sender.send(Input {
                    session: id,
                    generation,
                    kind: Inbound::Unreachable {
                        said: Vec::new(),
                        error,
                    },
                });
                wake.notify_one();
            }
        });
    }

    /// Start terminal session `id` again on its agent session. Nothing while
    /// it is archived, or its process is running or starting.
    pub(crate) fn resume_terminal(&mut self, id: u64) {
        if self
            .sessions
            .get(&id)
            .is_none_or(|held| held.state.closed || held.run.is_some())
        {
            return;
        }
        let several = self.find_agent_session(id);
        self.start_terminal(id, None, several);
    }

    /// Take what the window running terminal session `id` says of its
    /// process.
    pub(crate) fn terminal_stands(&mut self, id: u64, standing: Standing) {
        if self
            .session(id)
            .is_none_or(|state| state.mode != Mode::Terminal || state.closed)
        {
            return;
        }
        match standing {
            Standing::Running => {
                let serving = self.windows.serving::<terminals::Service>();
                let Some(held) = self.held(id) else {
                    return;
                };
                // A window whose connection dropped and came back is another
                // controller, its process still running.
                if held.run.is_none() {
                    let Some(host) = serving else {
                        return;
                    };
                    held.run = Some(Run::Terminal(Terminal::new(host)));
                }
                self.emit(id, Event::Running);
                self.answer_starter(id);
            }
            Standing::Exited => {
                self.find_agent_session(id);
                self.close(id);
            }
            Standing::Failed => {
                self.find_agent_session(id);
                if let Some(held) = self.held(id) {
                    held.stop();
                }
                self.emit(id, Event::Unreachable);
                self.flush(id);
            }
        }
    }

    fn answer_starter(&mut self, id: u64) {
        let Some(held) = self.held(id) else {
            return;
        };
        let started = held
            .state
            .navigation_key()
            .map(|key| Started {
                id: key.into_owned(),
                number: held.state.number.clone(),
                resumed: false,
            })
            .ok_or_else(|| "the terminal run has no ID".to_owned());
        if let Some(starter) = held.terminal().and_then(|terminal| terminal.starter.take()) {
            let _ = starter.send(started);
        }
    }

    /// Note whether the agent of terminal session `id` is at work. The end of
    /// its work is when its agent session is looked for: by then it is
    /// written down.
    pub(crate) fn terminal_works(&mut self, id: u64, working: bool) {
        let Some(terminal) = self.held(id).and_then(Held::terminal) else {
            return;
        };
        if std::mem::replace(&mut terminal.working, working) && !working {
            self.find_agent_session(id);
            self.flush(id);
        }
    }

    /// Let go of the terminal runs whose window has detached.
    pub(crate) fn drop_unhosted(&mut self) {
        let unhosted: Vec<u64> = self
            .sessions
            .iter()
            .filter(|(_, held)| {
                matches!(&held.run, Some(Run::Terminal(terminal))
                    if !self.windows.attached(terminal.host))
            })
            .map(|(id, _)| *id)
            .collect();
        for id in unhosted {
            self.find_agent_session(id);
            if let Some(held) = self.held(id) {
                held.stop();
            }
            self.emit(id, Event::Idle);
            self.flush(id);
        }
    }

    /// Attach every terminal run to its agent session, where it can be told,
    /// ahead of the process quitting under them.
    pub fn attach_terminals(&mut self) {
        let running: Vec<u64> = self
            .sessions
            .iter()
            .filter(|(_, held)| matches!(held.run, Some(Run::Terminal(_))))
            .map(|(id, _)| *id)
            .collect();
        for id in running {
            self.find_agent_session(id);
            self.flush(id);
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
            Some(On::Again(Program::Claude, agent_session))
                if !Logs::of(&launch.env).claude_wrote(agent_session) =>
            {
                launch.start_session(Program::Claude, agent_session)
            }
            Some(On::Again(program, agent_session)) => {
                launch.resume_session(*program, agent_session)
            }
            Some(On::Picked(program)) => launch.pick_session(*program),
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
    /// Cydonia's hook has reported it. Answers whether several Codex threads
    /// could be the run's, which leaves it attached to none.
    pub(crate) fn find_agent_session(&mut self, id: u64) -> bool {
        let Some(held) = self.sessions.get(&id) else {
            return false;
        };
        let state = &held.state;
        if state.mode != Mode::Terminal || state.agent_session.is_some() {
            return false;
        }
        let since = match &held.run {
            Some(Run::Terminal(terminal)) => terminal.began,
            _ => state.updated,
        };
        let found = match state.entry.program() {
            Some(Program::Codex) => {
                let taken: Vec<&str> = self
                    .sessions
                    .values()
                    .filter_map(|held| held.state.agent_session.as_deref())
                    .collect();
                let mut threads = Logs::local().codex_threads(&state.cwd, since, &taken);
                if threads.len() > 1 {
                    return true;
                }
                threads.pop()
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
        false
    }
}

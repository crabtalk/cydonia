//! The machine's one [`Runtime`], answering the projects, sessions, agents,
//! tables, articles, boards, canvases, designs, films, files, apps and windows services.

use cupola::{Emitter, Server, Service};
use protocol::{
    agents, apps, articles, boards, canvases, designs, files, films, projects, sessions, tables,
};
use runtime::{Runtime, answer::Answer};
use std::{
    future,
    sync::{Arc, Mutex, PoisonError},
};

/// The runtime behind one lock, and where the changes it makes go. Every
/// change a holder of the lock makes is emitted before the lock is let go:
/// changes reach the client in the order they were made, each call's before
/// its answer, and none is left over for a snapshot to carry twice.
#[derive(Clone)]
pub struct Machine {
    runtime: Arc<Mutex<Runtime>>,
    sessions: Emitter<sessions::Service>,
    agents: Emitter<agents::Service>,
    projects: Emitter<projects::Service>,
    tables: Emitter<tables::Service>,
    articles: Emitter<articles::Service>,
    boards: Emitter<boards::Service>,
    files: Emitter<files::Service>,
    apps: Emitter<apps::Service>,
    canvases: Emitter<canvases::Service>,
    designs: Emitter<designs::Service>,
    films: Emitter<films::Service>,
}

impl Machine {
    /// The runtime as this machine's files leave it, answering
    /// [`projects::Service`], [`sessions::Service`], [`agents::Service`], [`tables::Service`],
    /// [`articles::Service`], [`boards::Service`], [`canvases::Service`], [`designs::Service`],
    /// [`films::Service`], [`files::Service`], [`apps::Service`] and [`protocol::windows::Service`] on `server`.
    pub fn load(server: &Server) -> Self {
        let machine = Self {
            runtime: Arc::new(Mutex::new(Runtime::load())),
            sessions: server.emitter(),
            agents: server.emitter(),
            projects: server.emitter(),
            tables: server.emitter(),
            articles: server.emitter(),
            boards: server.emitter(),
            files: server.emitter(),
            apps: server.emitter(),
            canvases: server.emitter(),
            designs: server.emitter(),
            films: server.emitter(),
        };
        machine.answer::<sessions::Service>(server);
        machine.answer::<agents::Service>(server);
        machine.answer::<projects::Service>(server);
        machine.answer::<tables::Service>(server);
        machine.answer::<articles::Service>(server);
        machine.answer::<boards::Service>(server);
        machine.answer::<files::Service>(server);
        machine.answer::<apps::Service>(server);
        machine.answer::<canvases::Service>(server);
        machine.answer::<designs::Service>(server);
        machine.answer::<films::Service>(server);
        machine.answer_windows(server);
        machine
    }

    /// Answer service `S` on `server` from the runtime.
    fn answer<S: Service>(&self, server: &Server)
    where
        S::Request: Answer<Service = S>,
    {
        let answering = self.clone();
        server.register::<S, _, _>(move |request| {
            let response = answering.with(|runtime| runtime.answer(request));
            future::ready(Ok(response))
        });
    }

    /// Runs `f` on the runtime, then emits the changes it made.
    pub fn with<T>(&self, f: impl FnOnce(&mut Runtime) -> T) -> T {
        let mut runtime = self.runtime.lock().unwrap_or_else(PoisonError::into_inner);
        let out = f(&mut runtime);
        let outbox = runtime.take();
        for event in outbox.projects {
            let _ = self.projects.emit(&event);
        }
        for event in outbox.articles {
            let _ = self.articles.emit(&event);
        }
        for event in outbox.boards {
            let _ = self.boards.emit(&event);
        }
        for event in outbox.canvases {
            let _ = self.canvases.emit(&event);
        }
        for event in outbox.designs {
            let _ = self.designs.emit(&event);
        }
        for event in outbox.films {
            let _ = self.films.emit(&event);
        }
        for change in outbox.sessions {
            let _ = self.sessions.emit(&change);
        }
        if let Some(roster) = outbox.agents {
            let _ = self.agents.emit(&roster);
        }
        for event in outbox.tables {
            let _ = self.tables.emit(&event);
        }
        for event in outbox.files {
            let _ = self.files.emit(&event);
        }
        for event in outbox.apps {
            let _ = self.apps.emit(&event);
        }
        out
    }

    /// Applies what the agents say each time the runtime's waker fires. Never
    /// completes.
    pub async fn poll(&self) {
        let waker = self.with(|runtime| runtime.waker());
        loop {
            waker.notified().await;
            self.with(Runtime::poll);
        }
    }
}

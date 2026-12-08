//! The machine's one [`Runtime`], answering the projects, sessions, tables,
//! articles, boards, canvases, designs, files and windows services.

use cupola::{Emitter, Server};
use protocol::{articles, boards, canvases, designs, files, projects, sessions, tables};
use runtime::Runtime;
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
    projects: Emitter<projects::Service>,
    tables: Emitter<tables::Service>,
    articles: Emitter<articles::Service>,
    boards: Emitter<boards::Service>,
    files: Emitter<files::Service>,
    canvases: Emitter<canvases::Service>,
    designs: Emitter<designs::Service>,
}

impl Machine {
    /// The runtime as this machine's files leave it, answering
    /// [`projects::Service`], [`sessions::Service`], [`tables::Service`],
    /// [`articles::Service`], [`boards::Service`], [`canvases::Service`], [`designs::Service`],
    /// [`files::Service`] and [`protocol::windows::Service`] on `server`.
    pub fn load(server: &Server) -> Self {
        let machine = Self {
            runtime: Arc::new(Mutex::new(Runtime::load())),
            sessions: server.emitter(),
            projects: server.emitter(),
            tables: server.emitter(),
            articles: server.emitter(),
            boards: server.emitter(),
            files: server.emitter(),
            canvases: server.emitter(),
            designs: server.emitter(),
        };
        let answering = machine.clone();
        server.register::<sessions::Service, _, _>(move |request| {
            let response = answering.with(|runtime| sessions::dispatch(runtime, request));
            future::ready(Ok(response))
        });
        let answering = machine.clone();
        server.register::<projects::Service, _, _>(move |request| {
            let response = answering.with(|runtime| projects::dispatch(runtime, request));
            future::ready(Ok(response))
        });
        let answering = machine.clone();
        server.register::<tables::Service, _, _>(move |request| {
            let response = answering.with(|runtime| tables::dispatch(runtime, request));
            future::ready(Ok(response))
        });
        let answering = machine.clone();
        server.register::<articles::Service, _, _>(move |request| {
            let response =
                answering.with(|runtime| articles::dispatch(&mut *runtime.articles(), request));
            future::ready(Ok(response))
        });
        let answering = machine.clone();
        server.register::<boards::Service, _, _>(move |request| {
            let response =
                answering.with(|runtime| boards::dispatch(&mut *runtime.boards(), request));
            future::ready(Ok(response))
        });
        let answering = machine.clone();
        server.register::<files::Service, _, _>(move |request| {
            let response = answering.with(|runtime| files::dispatch(runtime, request));
            future::ready(Ok(response))
        });
        let answering = machine.clone();
        server.register::<canvases::Service, _, _>(move |request| {
            let response =
                answering.with(|runtime| canvases::dispatch(&mut *runtime.canvases(), request));
            future::ready(Ok(response))
        });
        let answering = machine.clone();
        server.register::<designs::Service, _, _>(move |request| {
            let response =
                answering.with(|runtime| designs::dispatch(&mut *runtime.designs(), request));
            future::ready(Ok(response))
        });
        machine.answer_windows(server);
        machine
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
        for change in outbox.sessions {
            let _ = self.sessions.emit(&change);
        }
        for event in outbox.tables {
            let _ = self.tables.emit(&event);
        }
        for event in outbox.files {
            let _ = self.files.emit(&event);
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

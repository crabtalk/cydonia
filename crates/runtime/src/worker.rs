//! A thread of the runtime's, running its jobs one at a time in the order they
//! were queued.

use std::sync::mpsc::{self, Sender};

type Job = Box<dyn FnOnce() + Send>;

#[derive(Clone)]
pub(crate) struct Worker {
    jobs: Sender<Job>,
}

impl Worker {
    pub(crate) fn start(name: &str) -> Self {
        let (jobs, queued) = mpsc::channel::<Job>();
        std::thread::Builder::new()
            .name(name.to_owned())
            .spawn(move || {
                for job in queued {
                    job();
                }
            })
            .unwrap_or_else(|error| panic!("failed to start {name}: {error}"));
        Self { jobs }
    }

    pub(crate) fn queue(&self, job: impl FnOnce() + Send + 'static) {
        let _ = self.jobs.send(Box::new(job));
    }

    /// Block until every job queued before this call has run.
    pub(crate) fn settle(&self) {
        let (done, finished) = mpsc::channel();
        self.queue(move || {
            let _ = done.send(());
        });
        let _ = finished.recv();
    }
}

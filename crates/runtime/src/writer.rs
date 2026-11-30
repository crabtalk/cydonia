//! The thread the runtime's files are written on, one write at a time in the
//! order they were asked for.

use std::sync::mpsc::{self, Sender};

type Job = Box<dyn FnOnce() + Send>;

pub(crate) struct Writer {
    jobs: Sender<Job>,
}

impl Writer {
    pub(crate) fn start() -> Self {
        let (jobs, queued) = mpsc::channel::<Job>();
        std::thread::Builder::new()
            .name("cydonia-writer".to_owned())
            .spawn(move || {
                for job in queued {
                    job();
                }
            })
            .expect("failed to start the writer thread");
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

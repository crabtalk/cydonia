//! A thread of the runtime's, running its jobs one at a time in the order they
//! were queued, and the answers jobs hand back to the runtime's poll.

use std::sync::{
    Arc,
    mpsc::{self, Sender},
};
use tokio::sync::{
    Notify,
    mpsc::{UnboundedReceiver, UnboundedSender, unbounded_channel},
};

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

/// Events made off the runtime's thread, each waiting for a take; `wake` is
/// notified as each arrives.
pub(crate) struct Answers<E> {
    pub(crate) sender: UnboundedSender<E>,
    inbox: UnboundedReceiver<E>,
    pub(crate) wake: Arc<Notify>,
}

impl<E: Send + 'static> Answers<E> {
    pub(crate) fn new(wake: Arc<Notify>) -> Self {
        let (sender, inbox) = unbounded_channel();
        Self {
            sender,
            inbox,
            wake,
        }
    }

    /// Run `job` on `worker`, and hand the event it answers to the next
    /// take.
    pub(crate) fn answer_on(&self, worker: &Worker, job: impl FnOnce() -> E + Send + 'static) {
        let (sender, wake) = (self.sender.clone(), self.wake.clone());
        worker.queue(move || {
            let _ = sender.send(job());
            wake.notify_one();
        });
    }

    /// The events arrived since the last take, in the order they arrived.
    pub(crate) fn take(&mut self) -> impl Iterator<Item = E> + '_ {
        std::iter::from_fn(|| self.inbox.try_recv().ok())
    }
}

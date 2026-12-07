//! A machine as a controller holds it over Cupola: its sessions followed from
//! a snapshot, and the controller attached again on every connection.

use cupola::{Client, Error, Events, client::session::Status};
use futures::{
    Stream, StreamExt as _,
    stream::{self, BoxStream},
};
use protocol::{
    session::{Change, State},
    sessions,
    window::Served,
    windows,
};
use std::{pin::pin, sync::Mutex};

/// One machine, reached through a [`Client`].
pub struct Remote {
    pub sessions: sessions::Client,
    pub windows: windows::Client,
    /// The controller the client is attached as, while it is.
    controller: Mutex<Option<u64>>,
}

/// What following a machine's sessions yields.
pub enum Followed {
    /// Every session the machine holds, in place of all held of it before.
    Snapshot(Vec<State>),
    Change(Change),
}

impl Remote {
    pub fn new(client: &Client) -> Self {
        Self {
            sessions: client.service::<sessions::Service>().into(),
            windows: client.service::<windows::Service>().into(),
            controller: Mutex::new(None),
        }
    }

    /// The machine's sessions: a snapshot, then every change after it. A
    /// server started afresh, or a change that does not decode, is followed
    /// from a new snapshot. Ends when the client is closed.
    pub fn follow(&self) -> BoxStream<'static, Followed> {
        let sessions = self.sessions.clone();
        stream::unfold(None::<Events<sessions::Service>>, move |mut events| {
            let sessions = sessions.clone();
            async move {
                loop {
                    let Some(following) = events.as_mut() else {
                        match sessions.follow().await {
                            Ok((snapshot, followed)) => {
                                return Some((Followed::Snapshot(snapshot), Some(followed)));
                            }
                            Err(Error::Restarted) => continue,
                            Err(_) => return None,
                        }
                    };
                    match following.next().await {
                        Some(Ok(change)) => return Some((Followed::Change(change), events)),
                        Some(Err(_)) => events = None,
                        None => return None,
                    }
                }
            }
        })
        .boxed()
    }

    /// Attach as a controller serving `serves` each time `statuses` turns to
    /// [`Status::Connected`]: the machine detaches a controller when its
    /// connection ends. Ends with `statuses`.
    pub async fn attach_on(&self, statuses: impl Stream<Item = Status>, serves: Vec<Served>) {
        let mut statuses = pin!(statuses);
        let mut connected = false;
        while let Some(status) = statuses.next().await {
            let was = std::mem::replace(&mut connected, status == Status::Connected);
            if !connected {
                *self.controller.lock().unwrap() = None;
            } else if !was {
                let attached = self.windows.attach(serves.clone()).await.ok();
                *self.controller.lock().unwrap() = attached;
            }
        }
    }

    /// Make this client the machine's most recently active controller: its
    /// window is the one in front. Nothing while it is not attached.
    pub async fn activate(&self) -> Result<(), Error> {
        let controller = *self.controller.lock().unwrap();
        match controller {
            Some(controller) => self.windows.activate(controller).await,
            None => Ok(()),
        }
    }
}

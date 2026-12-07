//! A machine followed and attached to through a session over memory wires,
//! each open of the transport a new wire to the same server.

use artifact::session::mode::Mode as SessionMode;
use cupola::{
    Client, Server,
    client::session::{Heartbeat, Link, Mode, Session, Status, Statuses, Transport},
    memory::Wire,
};
use cydonia_server::{
    machine::Machine,
    remote::{Followed, Remote},
};
use futures::{FutureExt as _, StreamExt as _, future::BoxFuture};
use protocol::{agent::Agent, choices::Choices, focus, session::Opening, window::Served};
use std::{
    sync::{Arc, Mutex},
    time::Duration,
};

const HEARTBEAT: Heartbeat = Heartbeat {
    interval: Duration::from_millis(20),
    timeout: Duration::from_millis(200),
    missed: 3,
};
const WAIT: Duration = Duration::from_secs(10);

/// Every open is a new wire to `server`.
struct Wires {
    server: Server,
    wires: Mutex<Vec<Wire>>,
}

impl Transport for Wires {
    fn open(&self, _: Mode) -> BoxFuture<'_, anyhow::Result<Link>> {
        let (wire, near, far) = Wire::pair();
        let server = self.server.clone();
        tokio::spawn(async move {
            let _ = server.attach(far).await;
        });
        self.wires.lock().unwrap().push(wire);
        futures::future::ready(Ok(Link {
            connection: near,
            exit: futures::future::pending().boxed(),
        }))
        .boxed()
    }
}

/// A machine's server, and a client kept attached to it by a running session.
fn connect(register: impl FnOnce(&Client)) -> (Machine, Arc<Session<Wires>>) {
    let (server, runner) = Server::new(protocol::VERSION);
    tokio::spawn(runner);
    let machine = Machine::load(&server);
    let polled = machine.clone();
    tokio::spawn(async move { polled.poll().await });
    let (client, runner) = Client::new(protocol::VERSION);
    tokio::spawn(runner);
    register(&client);
    let wires = Wires {
        server,
        wires: Mutex::new(Vec::new()),
    };
    let session = Arc::new(Session::with_heartbeat(client, wires, HEARTBEAT));
    let running = session.clone();
    tokio::spawn(async move { running.run().await });
    (machine, session)
}

/// Read `statuses` up to `wanted`.
async fn until(statuses: &mut Statuses, wanted: Status) {
    while let Some(status) = statuses.next().await {
        if status == wanted {
            return;
        }
    }
}

#[tokio::test]
async fn a_client_takes_the_snapshot_then_follows_the_changes() {
    let (_machine, session) = connect(|_| {});
    let remote = Remote::new(session.client());
    let mut followed = remote.follow();

    let Some(Followed::Snapshot(held)) = tokio::time::timeout(WAIT, followed.next()).await.unwrap()
    else {
        panic!("no snapshot first");
    };
    let cwd = std::env::temp_dir();
    let id = remote
        .sessions
        .open(Opening {
            entry: Agent {
                name: "test".into(),
                id: None,
                command: "/bin/false".into(),
                args: Vec::new(),
                env: Default::default(),
            },
            cwd,
            mode: SessionMode::Gui,
            preferences: Choices::default(),
            seed: None,
            identity: None,
            article: None,
        })
        .await
        .unwrap();
    assert!(held.iter().all(|state| state.id != id));
    let Some(Followed::Change(change)) = tokio::time::timeout(WAIT, followed.next()).await.unwrap()
    else {
        panic!("no change after the snapshot");
    };
    assert_eq!(change.session, id);
}

#[tokio::test]
async fn the_controller_attaches_again_on_every_reconnect() {
    let (machine, session) = connect(|client| {
        client
            .register::<focus::Service, _, _>(|_| async { Ok(focus::Response::shown(Vec::new())) });
    });
    let windows = machine.with(|runtime| runtime.windows.clone());
    let remote = Arc::new(Remote::new(session.client()));
    let mut statuses = session.statuses();
    let attaching = remote.clone();
    let watched = session.statuses();
    tokio::spawn(async move { attaching.attach_on(watched, vec![Served::Focus]).await });
    let served = || async {
        while windows
            .call::<focus::Service>(focus::Request::shown {})
            .is_err()
        {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    };

    tokio::time::timeout(WAIT, until(&mut statuses, Status::Connected))
        .await
        .unwrap();
    tokio::time::timeout(WAIT, served()).await.unwrap();
    session
        .transport()
        .wires
        .lock()
        .unwrap()
        .last()
        .unwrap()
        .sever();
    tokio::time::timeout(WAIT, until(&mut statuses, Status::Reconnecting))
        .await
        .unwrap();
    tokio::time::timeout(WAIT, until(&mut statuses, Status::Connected))
        .await
        .unwrap();
    tokio::time::timeout(WAIT, served()).await.unwrap();
    remote.activate().await.unwrap();
}

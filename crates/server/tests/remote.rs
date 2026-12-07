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
    remote::{Event, Followed, Remote, Snapshot},
};
use futures::{FutureExt as _, StreamExt as _, future::BoxFuture, stream::BoxStream};
use protocol::{
    agent::Agent, board, choices::Choices, focus, project, projects, session::Opening,
    window::Served,
};
use std::{
    path::PathBuf,
    sync::{
        Arc, Mutex,
        atomic::{AtomicU64, Ordering},
    },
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

/// An empty directory of its own, gone when dropped.
struct Scratch(PathBuf);

impl Scratch {
    fn new() -> Self {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let path = std::env::temp_dir().join(format!(
            "cydonia-remote-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        std::fs::create_dir_all(&path).unwrap();
        Self(path)
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// The snapshot `followed` starts with.
async fn snapshot(followed: &mut BoxStream<'static, Followed>) -> Box<Snapshot> {
    match tokio::time::timeout(WAIT, followed.next()).await.unwrap() {
        Some(Followed::Snapshot(snapshot)) => snapshot,
        _ => panic!("no snapshot first"),
    }
}

/// Read `followed` up to the first event `wanted` keeps.
async fn until_event<T>(
    followed: &mut BoxStream<'static, Followed>,
    wanted: impl Fn(Event) -> Option<T>,
) -> T {
    loop {
        match tokio::time::timeout(WAIT, followed.next()).await.unwrap() {
            Some(Followed::Event(event)) => {
                if let Some(kept) = wanted(*event) {
                    return kept;
                }
            }
            Some(Followed::Snapshot(_)) => {}
            None => panic!("the machine stopped being followed"),
        }
    }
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

    let Some(Followed::Snapshot(snapshot)) =
        tokio::time::timeout(WAIT, followed.next()).await.unwrap()
    else {
        panic!("no snapshot first");
    };
    let held = snapshot.sessions;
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
            preferences: Some(Choices::default()),
            seed: None,
            identity: None,
            article: None,
        })
        .await
        .unwrap();
    assert!(held.iter().all(|state| state.id != id));
    let change = until_event(&mut followed, |event| match event {
        Event::Session(change) => Some(change),
        _ => None,
    })
    .await;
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

#[tokio::test]
async fn a_project_opened_on_the_machine_is_listed() {
    let (_machine, session) = connect(|_| {});
    let remote = Remote::new(session.client());
    let mut followed = remote.follow();
    let scratch = Scratch::new();
    assert!(
        snapshot(&mut followed)
            .await
            .projects
            .iter()
            .all(|open| open.path != scratch.0)
    );

    let opened = remote
        .projects
        .open_project(scratch.0.clone())
        .await
        .unwrap();
    let event = until_event(&mut followed, |event| match event {
        Event::Project(project::Event::Opened(project)) => Some(project),
        _ => None,
    })
    .await;
    assert_eq!(event, opened);

    let mut again = remote.follow();
    let listed = snapshot(&mut again).await;
    assert!(listed.projects.contains(&opened));
}

#[tokio::test]
async fn a_card_added_on_the_machine_arrives() {
    let (_machine, session) = connect(|_| {});
    let remote = Remote::new(session.client());
    let mut followed = remote.follow();
    snapshot(&mut followed).await;
    let scratch = Scratch::new();
    remote
        .projects
        .open_project(scratch.0.clone())
        .await
        .unwrap();
    let held = remote
        .boards
        .create(
            scratch.0.clone(),
            "Work".into(),
            "WORK".into(),
            Default::default(),
        )
        .await
        .unwrap()
        .unwrap();
    let column = remote
        .boards
        .add_column(
            scratch.0.clone(),
            held.board.id.clone(),
            "Todo".into(),
            None,
            false,
        )
        .await
        .unwrap()
        .unwrap();

    let card = remote
        .boards
        .add_card(
            scratch.0.clone(),
            held.board.id.clone(),
            column,
            "Ship it".into(),
            false,
            None,
        )
        .await
        .unwrap();
    assert!(card.is_some());
    let board = until_event(&mut followed, |event| match event {
        Event::Board(board::Event::Changed { board, .. })
            if board
                .board
                .columns
                .iter()
                .flat_map(|column| &column.cards)
                .any(|card| card.text == "Ship it") =>
        {
            Some(board)
        }
        _ => None,
    })
    .await;
    assert_eq!(board.board.id, held.board.id);
}

#[tokio::test]
async fn a_call_made_while_disconnected_lands_after_reconnect_before_the_next_snapshot() {
    let (_machine, session) = connect(|_| {});
    let remote = Remote::new(session.client());
    let mut statuses = session.statuses();
    tokio::time::timeout(WAIT, until(&mut statuses, Status::Connected))
        .await
        .unwrap();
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
    let scratch = Scratch::new();

    let open = projects::Request::open_project {
        path: scratch.0.clone(),
    };
    let answered = tokio::time::timeout(WAIT, remote.call::<projects::Service>(&open))
        .await
        .unwrap()
        .unwrap();
    let projects::Response::open_project(opened) = answered else {
        panic!("not the answer to open_project");
    };
    let mut followed = remote.follow();
    assert!(snapshot(&mut followed).await.projects.contains(&opened));
}

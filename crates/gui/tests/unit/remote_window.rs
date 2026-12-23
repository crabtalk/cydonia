//! A machine's runtime calling the window services, over memory wires: each
//! call reaches the window's handler as that machine's, and a project at the
//! same path on this machine is left alone.

use super::*;
use crate::model::{
    host::{Asks, Host},
    machines::{Machines, SERVES},
    project::Machine,
    session::SessionId,
    settings::Settings,
    state,
    workspace::{Opening, Workspace},
};
use artifact::project::{Project as _, fs};
use bezel::gpui;
use cupola::{Client, Server, Service, client::host::HostId, memory::Wire};
use cydonia_server::remote::Remote;
use futures::{FutureExt as _, channel::oneshot};
use protocol::{
    agent::{Agent, Identity},
    article::Change,
    editors, file, files, focus,
    session::{self, Connection},
    sessions::Handler as _,
    terminals,
};
use runtime::windows::Windows;
use std::{
    sync::Arc,
    time::{Duration, Instant},
};

const WAIT: Duration = Duration::from_secs(10);

#[gpui::test]
fn a_machines_calls_reach_its_projects_and_not_this_machines(cx: &mut gpui::TestAppContext) {
    let scratch = Scratch::new("remote-window");
    let path = scratch.project("one");
    fs::Project::new(&path).create_article("# Guide").unwrap();
    let (window, workspace, machine, saved, _) = attached(cx);

    // The same directory open on this machine, its article in front, and on
    // the machine, its article loaded beside it.
    window
        .update(cx, |root, window, cx| {
            root.workspace
                .update(cx, |workspace, cx| workspace.open_project(path.clone(), cx));
            root.open_article(0, 0, Opening::Preview, window, cx);
            root.workspace.update(cx, |workspace, cx| {
                workspace.open_project_on(saved, path.clone(), cx)
            });
        })
        .unwrap();
    let there = until(cx, |cx| {
        workspace
            .read(cx)
            .projects
            .iter()
            .position(|open| open.machine == saved && !open.articles.is_empty())
    });
    workspace.update(cx, |workspace, cx| workspace.load_article(there, 0, cx));
    let text = |machine: Machine, cx: &gpui::App| {
        let workspace = workspace.read(cx);
        let open = workspace
            .projects
            .iter()
            .find(|open| open.machine == machine)?;
        Some(open.articles[0].document.as_ref()?.read(cx).source())
    };
    until(cx, |cx| {
        text(saved, cx).filter(|text| text.contains("Guide"))
    });
    let here = cx.update(|cx| text(Machine::Local, cx)).expect("open here");
    let article = cx.update(|cx| workspace.read(cx).projects[there].articles[0].id.clone());
    window
        .update(cx, |root, window, cx| root.sync_leaves(window, cx))
        .unwrap();

    let windows = machine.with(|runtime| runtime.windows.clone());
    let local = cx.update(|cx| cx.global::<Host>().runtime.windows.clone());
    let shown = |windows: &Windows, cx: &mut gpui::TestAppContext| match call::<focus::Service>(
        windows,
        focus::Request::shown {},
        cx,
    ) {
        focus::Response::shown(shown) => shown.len(),
        _ => panic!("another operation"),
    };
    assert_eq!(
        shown(&windows, cx),
        0,
        "this machine's article is not the machine's"
    );
    assert_eq!(shown(&local, cx), 1);

    let edit = editors::Request::edit {
        project: path.clone(),
        article,
        change: Change::Whole("# Remote\n".into()),
    };
    assert!(matches!(
        call::<editors::Service>(&windows, edit, cx),
        editors::Response::edit(Ok(()))
    ));
    cx.update(|cx| {
        assert_eq!(text(saved, cx).as_deref(), Some("# Remote\n"));
        assert_eq!(text(Machine::Local, cx), Some(here));
    });

    call::<focus::Service>(&windows, focus::Request::front { project: path }, cx);
    until(cx, |cx| {
        let workspace = workspace.read(cx);
        (workspace.active_project()?.machine == saved).then_some(())
    });
}

#[gpui::test]
fn a_machines_terminal_run_starts_on_it_and_reports_back_to_it(cx: &mut gpui::TestAppContext) {
    let scratch = Scratch::new("remote-terminal");
    let path = scratch.project("one");
    let (_window, workspace, machine, saved, remote) = attached(cx);
    workspace.update(cx, |workspace, cx| {
        workspace.open_project_on(saved, path.clone(), cx)
    });
    until(cx, |cx| {
        let workspace = workspace.read(cx);
        workspace
            .projects
            .iter()
            .any(|open| open.machine == saved)
            .then_some(())
    });

    // A terminal run the machine opened, asked of the window before the
    // window holds it, and held once the machine is followed again.
    let id = machine.with(|runtime| {
        runtime.open(session::Opening {
            entry: Agent {
                name: "custom".into(),
                id: None,
                command: "".into(),
                args: Vec::new(),
                env: Default::default(),
            },
            cwd: path.clone(),
            mode: artifact::session::mode::Mode::Terminal,
            preferences: None,
            seed: None,
            identity: None,
        })
    });
    let windows = machine.with(|runtime| runtime.windows.clone());
    let start = terminals::Request::start {
        session: id,
        launch: None,
    };
    assert!(matches!(
        call::<terminals::Service>(&windows, start, cx),
        terminals::Response::start(())
    ));
    cx.update(|cx| Host::reach(cx, "7".parse().unwrap(), remote.clone()));

    // The window ran it as the machine's session, and its failure to start
    // reached the machine, which told the window the session is lost.
    let held = SessionId { machine: saved, id };
    until(cx, |cx| {
        let chat = workspace.read(cx).session_entity(held)?.read(cx);
        let standing = chat.terminal.as_ref()?.read(cx).state.standing();
        (standing == Some(session::Standing::Failed) && chat.state.connection == Connection::Lost)
            .then_some(())
    });
}

#[gpui::test]
fn a_call_made_while_a_machine_is_not_followed_is_sent_once_it_is(cx: &mut gpui::TestAppContext) {
    let scratch = Scratch::new("remote-queued");
    let path = scratch.project("one").join("note.txt");
    let (_window, _workspace, _machine, saved, remote) = attached(cx);
    let Machine::Saved(id) = saved else {
        unreachable!()
    };

    cx.update(|cx| Host::release(cx, id));
    let mut answer: oneshot::Receiver<file::Event> = cx.update(|cx| {
        Host::ask(cx, saved, |ticket| files::Request::write {
            path: path.clone(),
            bytes: b"queued".to_vec(),
            over: None,
            ticket,
        })
    });
    cx.run_until_parked();
    assert!(matches!(answer.try_recv(), Ok(None)));
    assert!(!path.exists());

    // Followed again, but not until its snapshot arrives: a call made now
    // waits for it too.
    let mut listed: oneshot::Receiver<file::Event> = cx.update(|cx| {
        Host::reach(cx, id, remote.clone());
        Host::ask(cx, saved, |ticket| files::Request::directories {
            path: path.parent().map(Into::into),
            ticket,
        })
    });
    let written = until(cx, |_| answer.try_recv().ok().flatten());
    assert!(matches!(
        written,
        file::Event::Written { result: Ok(()), .. }
    ));
    assert_eq!(std::fs::read(&path).unwrap(), b"queued");
    let listed = until(cx, |_| listed.try_recv().ok().flatten());
    assert!(matches!(
        listed,
        file::Event::Directories {
            directories: Ok(_),
            ..
        }
    ));
}

/// An agent made and renamed on a connected machine is that machine's alone,
/// and its links find it there by either handle.
#[gpui::test]
fn a_machines_agents_are_kept_and_changed_on_it(cx: &mut gpui::TestAppContext) {
    let scratch = Scratch::new("remote-agents");
    let path = scratch.project("one");
    let (_window, workspace, machine, saved, _) = attached(cx);
    let made = workspace.update(cx, |workspace, cx| {
        workspace.open_project_on(saved, path.clone(), cx);
        let identity = Identity::new("Alice", path.clone(), "test", Default::default());
        workspace.create_identity(saved, identity, cx)
    });
    let id = answered(cx, made).unwrap();
    let mut renamed = workspace.read_with(cx, |workspace, _| {
        assert!(workspace.identity(&id).is_none(), "not this machine's");
        workspace.identity_on(saved, &id).unwrap().clone()
    });
    renamed.handle = "ally".to_owned();
    let update = workspace.update(cx, |workspace, cx| {
        workspace.update_identity(saved, renamed, cx)
    });
    answered(cx, update).unwrap();

    until(cx, |cx| {
        let workspace = workspace.read(cx);
        workspace
            .projects
            .iter()
            .any(|open| open.machine == saved)
            .then_some(())
    });
    workspace.read_with(cx, |workspace, _| {
        for link in ["one@alice", "one@ally"] {
            let (machine, identity) = workspace.agent_named(link).unwrap();
            assert_eq!((machine, &identity.id), (saved, &id));
        }
    });
    workspace.update(cx, |workspace, cx| {
        workspace.remove_identity(saved, &id, cx)
    });
    until(cx, |cx| {
        let workspace = workspace.read(cx);
        workspace.identity_on(saved, &id).is_none().then_some(())
    });
    assert!(machine.with(|runtime| runtime.roster().identities.is_empty()));
}

/// Run the app until `task` answers.
fn answered<T: 'static>(cx: &mut gpui::TestAppContext, task: gpui::Task<T>) -> T {
    let mut task = Box::pin(task);
    until(cx, |_| (&mut task).now_or_never())
}

/// A window, and machine 7 over memory wires, connected, followed and
/// attached as the window serving [`SERVES`].
pub(crate) fn attached(
    cx: &mut gpui::TestAppContext,
) -> (
    gpui::WindowHandle<Cydonia>,
    gpui::Entity<Workspace>,
    cydonia_server::machine::Machine,
    Machine,
    Arc<Remote>,
) {
    cx.update(|cx| Theme::install(bezel::theme::Appearance::Light, cx));
    let window = cx.add_window(|window, cx| {
        Cydonia::new(Settings::default(), state::State::default(), window, cx)
    });
    let workspace = window
        .update(cx, |root, _, _| root.workspace.clone())
        .unwrap();

    let id: HostId = "7".parse().unwrap();
    let saved = Machine::Saved(id);
    let (server, runner) = Server::new(protocol::VERSION);
    cx.background_executor.spawn(runner).detach();
    let machine = cydonia_server::machine::Machine::load(&server);
    let polled = machine.clone();
    cx.background_executor
        .spawn(async move { polled.poll().await })
        .detach();
    let (client, runner) = Client::new(protocol::VERSION);
    cx.background_executor.spawn(runner).detach();
    let asks = cx.update(Asks::of);
    Machines::serve(&asks, id, &client);
    let (_wire, near, far) = Wire::pair();
    let attaching = client.clone();
    cx.background_executor
        .spawn(async move { attaching.attach(near).await })
        .detach();
    cx.background_executor
        .spawn(async move { server.attach(far).await })
        .detach();
    let remote = Arc::new(Remote::new(&client));
    cx.update(|cx| {
        Host::reach(cx, id, remote.clone());
        Host::set_connected(cx, id, true);
    });
    let attaching = remote.windows.clone();
    wait(cx, async move { attaching.attach(SERVES.to_vec()).await }).expect("attached");
    (window, workspace, machine, saved, remote)
}

/// Make call `request` on `windows` and wait for the window's answer.
fn call<S: Service>(
    windows: &Windows,
    request: S::Request,
    cx: &mut gpui::TestAppContext,
) -> S::Response {
    let asked = windows.call::<S>(request).expect("a controller serves it");
    wait(cx, asked).expect("answered")
}

/// Run `future` on the test's executor until it finishes.
fn wait<T: Send + 'static>(
    cx: &mut gpui::TestAppContext,
    future: impl Future<Output = T> + Send + 'static,
) -> T {
    let (sent, mut answer) = oneshot::channel();
    cx.background_executor
        .spawn(async move {
            let _ = sent.send(future.await);
        })
        .detach();
    until(cx, |_| answer.try_recv().ok().flatten())
}

/// Run the app until `ready` holds something, the machine's own threads
/// given time between runs.
pub(crate) fn until<T>(
    cx: &mut gpui::TestAppContext,
    mut ready: impl FnMut(&gpui::App) -> Option<T>,
) -> T {
    let start = Instant::now();
    loop {
        cx.run_until_parked();
        if let Some(found) = cx.update(|cx| ready(cx)) {
            return found;
        }
        assert!(start.elapsed() < WAIT, "timed out");
        std::thread::sleep(Duration::from_millis(5));
    }
}

/// A scratch project, and a config directory beside it that the test's writes
/// land in — see the same guard in `tests/unit/open_entries.rs`.
pub(crate) struct Scratch(std::path::PathBuf);

impl Scratch {
    pub(crate) fn new(name: &str) -> Self {
        let root = std::env::temp_dir().join(format!("cydonia-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(root.join("config")).unwrap();
        unsafe { std::env::set_var("XDG_CONFIG_HOME", root.join("config")) };
        Self(root)
    }

    pub(crate) fn project(&self, name: &str) -> std::path::PathBuf {
        let path = self.0.join(name);
        std::fs::create_dir_all(&path).unwrap();
        path
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

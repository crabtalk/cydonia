//! The mirror of a machine's files, over memory wires: a tracked file is
//! fetched by its hash and linked, a change fetches the new content, and what
//! is held shows with the machine not connected; the blobs keep to their cap,
//! the least recently used unpinned one going first.

use super::{Mirror, blobs::Blobs};
use crate::model::{
    host::{Asks, Host},
    machines::Machines,
    project::Machine,
};
use bezel::gpui;
use cupola::{Client, Server, client::host::HostId, memory::Wire};
use cydonia_server::remote::Remote;
use runtime::Runtime;
use std::{
    collections::HashSet,
    path::{Path, PathBuf},
    sync::Arc,
    time::{Duration, Instant},
};

const WAIT: Duration = Duration::from_secs(10);

#[gpui::test]
fn a_tracked_file_is_fetched_by_its_hash_and_shows_while_disconnected(
    cx: &mut gpui::TestAppContext,
) {
    let scratch = Scratch::new("mirror");
    let picture = scratch.0.join("project/assets/a.png");
    std::fs::create_dir_all(picture.parent().unwrap()).unwrap();
    std::fs::write(&picture, "one").unwrap();
    cx.update(|cx| Host::install(Runtime::load(), cx));

    let id: HostId = "9".parse().unwrap();
    let (server, runner) = Server::new(protocol::VERSION);
    cx.background_executor.spawn(runner).detach();
    let machine = cydonia_server::machine::Machine::load(&server);
    cx.background_executor
        .spawn(async move { machine.poll().await })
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

    let local = cx.update(|cx| Mirror::local(cx, Machine::Saved(id), &picture));
    assert_ne!(local, picture);
    let tracked = cx
        .update(|cx| Mirror::track(cx, &local))
        .expect("another machine's file is tracked");
    until(cx, |_| read(&local).filter(|bytes| bytes == "one"));
    until(cx, |cx| tracked.read(cx).ready.then_some(()));

    let version = |cx: &mut gpui::TestAppContext| {
        cx.update(|cx| Mirror::version(cx, local.parent().unwrap()))
    };
    assert_eq!(version(cx), None, "only the picture itself is tracked");
    let first = cx.update(|cx| Mirror::version(cx, &local));
    assert!(first.is_some());

    // Let the machine's watch settle before writing.
    std::thread::sleep(Duration::from_millis(200));
    std::fs::write(&picture, "two!").unwrap();
    until(cx, |_| read(&local).filter(|bytes| bytes == "two!"));
    until(cx, |cx| {
        Mirror::version(cx, &local).filter(|version| Some(version) != first.as_ref())
    });
    let blobs = cx.update(|cx| {
        let mirror = cx.global::<Mirror>();
        [b"one".as_slice(), b"two!"].map(|bytes| {
            mirror
                .blobs
                .path(id, &artifact::project::version(bytes))
                .is_file()
        })
    });
    assert_eq!(blobs, [true, true], "each content is a blob of its own");

    drop(tracked);
    until(cx, |_| (!local.exists()).then_some(()));
    cx.update(|cx| Host::release(cx, id));
    assert!(!cx.update(|cx| Host::connected(cx, Machine::Saved(id))));
    let _tracked = cx.update(|cx| Mirror::track(cx, &local));
    until(cx, |_| read(&local).filter(|bytes| bytes == "two!"));
}

#[test]
fn the_blobs_keep_to_their_cap_dropping_the_least_recently_used_unpinned() {
    let scratch = Scratch::new("mirror-cap");
    let id: HostId = "3".parse().unwrap();
    let mut blobs = Blobs::new(scratch.0.clone(), 10);
    let put = |blobs: &mut Blobs, hash: &str, pinned: &HashSet<(HostId, String)>| {
        let path = blobs.path(id, hash);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, "four").unwrap();
        blobs.add(id, hash, pinned);
        std::thread::sleep(Duration::from_millis(5));
    };
    let none = HashSet::new();
    put(&mut blobs, "a", &none);
    put(&mut blobs, "b", &none);
    blobs
        .link(id, "a", &scratch.0.join("linked/a.png"))
        .unwrap();
    std::thread::sleep(Duration::from_millis(5));
    put(&mut blobs, "c", &none);
    let held = |blobs: &mut Blobs| ["a", "b", "c", "d"].map(|hash| blobs.has(id, hash));
    assert_eq!(
        held(&mut blobs),
        [true, false, true, false],
        "b was used last longest ago"
    );

    let pinned = HashSet::from([(id, "a".to_owned())]);
    put(&mut blobs, "d", &pinned);
    assert_eq!(held(&mut blobs), [true, false, false, true], "a is pinned");
    assert!(!blobs.path(id, "c").exists());

    blobs.remove(id);
    assert_eq!(held(&mut blobs), [false; 4]);
    assert!(!scratch.0.join("3").exists());
}

fn read(path: &Path) -> Option<String> {
    std::fs::read_to_string(path).ok()
}

/// Run the app until `ready` holds something, the machine's own threads
/// given time between runs.
fn until<T>(cx: &mut gpui::TestAppContext, mut ready: impl FnMut(&gpui::App) -> Option<T>) -> T {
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

/// A scratch directory, which the data and config directories are put in.
struct Scratch(PathBuf);

impl Scratch {
    fn new(name: &str) -> Self {
        let root = std::env::temp_dir().join(format!("cydonia-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(root.join("config")).unwrap();
        unsafe {
            std::env::set_var("XDG_CONFIG_HOME", root.join("config"));
            std::env::set_var("XDG_DATA_HOME", root.join("data"));
        }
        Self(root)
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

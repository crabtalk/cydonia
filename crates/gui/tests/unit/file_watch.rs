use crate::model::disk::{Disk, Files as _};
use artifact::testing::Scratch;
use std::{sync::mpsc, time::Duration};

#[test]
fn directory_watch_survives_atomic_save_deletion_and_recreation() {
    let dir = Scratch::new("file-watch");
    let path = dir.path().join("note.md");
    std::fs::write(&path, "first").unwrap();
    let (tx, rx) = mpsc::channel();
    let _watch = Disk
        .watch(
            &path,
            Box::new(move || {
                let _ = tx.send(());
            }),
        )
        .unwrap();
    let replacement = dir.path().join("replacement.md");
    std::fs::write(&replacement, "second").unwrap();
    std::fs::rename(&replacement, &path).unwrap();
    rx.recv_timeout(Duration::from_secs(5)).unwrap();
    assert_eq!(Disk.read_text(&path).unwrap(), "second");
    while rx.try_recv().is_ok() {}
    std::fs::remove_file(&path).unwrap();
    rx.recv_timeout(Duration::from_secs(5)).unwrap();
    assert!(Disk.read_text(&path).is_err());
    while rx.try_recv().is_ok() {}
    std::fs::write(&path, "third").unwrap();
    rx.recv_timeout(Duration::from_secs(5)).unwrap();
    assert_eq!(Disk.read_text(&path).unwrap(), "third");
}

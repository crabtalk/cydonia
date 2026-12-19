use crate::model::{
    disk::{self, Files},
    file::File,
    project::Machine,
    workspace::Workspace,
};
use bezel::{
    gpui,
    gpui::{TestAppContext, WeakEntity},
};
use std::{path::PathBuf, sync::Arc};

/// Files held in memory, installed as the files the app reads.
fn held(cx: &mut TestAppContext) {
    cx.update(|cx| <dyn Files>::install(Arc::new(disk::Memory::default()), cx));
}

#[gpui::test]
fn repeated_opens_share_the_source(cx: &mut TestAppContext) {
    held(cx);
    let path = PathBuf::from("/project/shared.md");
    let first = cx.update(|cx| {
        File::open(
            Machine::Local,
            path.clone(),
            WeakEntity::<Workspace>::new_invalid(),
            cx,
        )
    });
    let alias = path
        .parent()
        .unwrap()
        .join(".")
        .join(path.file_name().unwrap());
    let second = cx.update(|cx| File::open(Machine::Local, alias, WeakEntity::new_invalid(), cx));
    assert_eq!(first.entity_id(), second.entity_id());
}

#[gpui::test]
fn local_publication_rejects_an_older_background_result(cx: &mut TestAppContext) {
    held(cx);
    let file = cx.update(|cx| {
        File::open(
            Machine::Local,
            PathBuf::from("/project/missing.md"),
            WeakEntity::new_invalid(),
            cx,
        )
    });
    file.update(cx, |file, cx| {
        let initial = file.revision;
        file.publish(Ok("saved".into()), cx);
        file.receive(initial, Ok("old read".into()), cx);
        assert_eq!(file.result, Some(Ok("saved".into())));
        file.receive(file.revision, Err("deleted".into()), cx);
        assert_eq!(file.result, Some(Err("deleted".into())));
        file.receive(file.revision, Ok("recreated".into()), cx);
        assert_eq!(file.result, Some(Ok("recreated".into())));
    });
}

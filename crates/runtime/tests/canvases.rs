use artifact::{
    canvas::{Canvas, Document, Edit},
    project::{Project as _, fs},
};
use cydonia_runtime::Runtime;
use protocol::{canvas::Event, canvases::Handler as _, projects::Handler as _};
use std::{
    path::PathBuf,
    sync::atomic::{AtomicU64, Ordering},
};

struct Scratch(PathBuf);

impl Scratch {
    fn new() -> Self {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let path = std::env::temp_dir().join(format!(
            "cydonia-canvases-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        std::fs::create_dir_all(&path).unwrap();
        Self(path)
    }

    fn store(&self) -> fs::Project {
        fs::Project::new(&self.0)
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn document(text: &str) -> Document {
    Document::parse(&format!(
        r#"{{"nodes":[{{"id":"a","type":"text","x":0,"y":0,"width":200,"height":100,"text":"{text}"}}]}}"#
    ))
    .unwrap()
}

fn text(canvas: &Canvas) -> Option<&str> {
    canvas.document.nodes[0].text.as_deref()
}

/// A runtime holding `scratch` open with one canvas, its events taken.
fn canvas(runtime: &mut Runtime, scratch: &Scratch) -> Canvas {
    runtime.open_project(scratch.0.clone());
    let made = runtime
        .canvases()
        .create(scratch.0.clone(), "Map".into(), document("first"))
        .unwrap();
    runtime.settle_writes();
    runtime.take();
    made.into()
}

#[test]
fn opening_a_project_lists_its_canvases_and_a_save_is_emitted_and_saved() {
    let scratch = Scratch::new();
    scratch
        .store()
        .create_canvas("Map", &document("first"))
        .unwrap();
    let mut runtime = Runtime::load();
    runtime.open_project(scratch.0.clone());
    let listed = runtime.take().canvases;
    let [Event::Listed(shelf)] = listed.as_slice() else {
        panic!("{listed:?}");
    };
    let held = Canvas::from(shelf.canvases[0].clone());

    let saved = runtime
        .canvases()
        .save(
            scratch.0.clone(),
            held.id.clone(),
            document("second"),
            held.version.clone().unwrap(),
        )
        .unwrap();
    let events = runtime.take().canvases;
    let [Event::Changed { canvas, .. }] = events.as_slice() else {
        panic!("{events:?}");
    };
    assert_eq!(canvas, &saved);

    runtime.settle_writes();
    let on_disk = scratch.store().canvas(&held.id).unwrap();
    assert_eq!(text(&on_disk), Some("second"));
    assert_eq!(on_disk.version, saved.version);
}

#[test]
fn a_write_from_a_version_not_held_is_refused_and_changes_nothing() {
    let scratch = Scratch::new();
    let mut runtime = Runtime::load();
    let made = canvas(&mut runtime, &scratch);
    let path = scratch.0.clone();
    let stale = "not a version".to_owned();

    let saved =
        runtime
            .canvases()
            .save(path.clone(), made.id.clone(), document("x"), stale.clone());
    assert!(saved.unwrap_err().contains("changed"));
    let edit = Edit {
        remove_nodes: vec!["a".into()],
        ..Edit::default()
    };
    let edited = runtime
        .canvases()
        .edit(path.clone(), made.id.clone(), edit, stale);
    assert!(edited.unwrap_err().contains("changed"));
    let mut flat = document("x").nodes[0].clone();
    flat.height = 0;
    let invalid = Edit {
        nodes: vec![flat],
        ..Edit::default()
    };
    let refused = runtime.canvases().edit(
        path.clone(),
        made.id.clone(),
        invalid,
        made.version.clone().unwrap(),
    );
    assert!(refused.is_err());
    assert!(runtime.take().canvases.is_empty());
    let held = Canvas::from(runtime.canvases().read(path, made.id.clone()).unwrap());
    assert_eq!(held.version, made.version);
}

/// Over another writer's save, a document the window saved is refused and
/// disk keeps theirs; an edit is made again on top of theirs.
#[test]
fn another_writers_save_refuses_a_document_and_takes_an_edit_on_top() {
    let scratch = Scratch::new();
    let mut runtime = Runtime::load();
    let made = canvas(&mut runtime, &scratch);
    let path = scratch.0.clone();
    let other = scratch.store();
    let theirs = |text: &str| {
        let mut theirs = other.canvas(&made.id).unwrap();
        theirs.document = document(text);
        other.save_canvas(&mut theirs).unwrap();
    };

    theirs("theirs");
    runtime
        .canvases()
        .save(
            path.clone(),
            made.id.clone(),
            document("mine"),
            made.version.clone().unwrap(),
        )
        .unwrap();
    runtime.settle_writes();
    assert_eq!(text(&other.canvas(&made.id).unwrap()), Some("theirs"));
    let events = runtime.take().canvases;
    let Some(Event::Refused { canvas, .. }) = events.last() else {
        panic!("{events:?}");
    };
    assert_eq!(text(&Canvas::from(canvas.clone())), Some("theirs"));
    let held = Canvas::from(
        runtime
            .canvases()
            .read(path.clone(), made.id.clone())
            .unwrap(),
    );
    assert_eq!(text(&held), Some("theirs"));

    theirs("again");
    let mut added = document("mine").nodes[0].clone();
    added.id = "b".into();
    let edit = Edit {
        nodes: vec![added],
        ..Edit::default()
    };
    runtime
        .canvases()
        .edit(path.clone(), made.id.clone(), edit, held.version.unwrap())
        .unwrap();
    runtime.settle_writes();
    let on_disk = other.canvas(&made.id).unwrap();
    assert_eq!(text(&on_disk), Some("again"));
    assert_eq!(on_disk.document.nodes[1].id, "b");
    let events = runtime.take().canvases;
    let Some(Event::Read { canvas, .. }) = events.last() else {
        panic!("{events:?}");
    };
    assert_eq!(canvas.version, on_disk.version);
}

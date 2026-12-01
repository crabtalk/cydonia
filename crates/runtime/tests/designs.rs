use artifact::{
    design::{Cell, Design},
    project::{Project as _, fs},
};
use cydonia_runtime::Runtime;
use protocol::{design::Event, designs::Handler as _, projects::Handler as _};
use std::{
    path::PathBuf,
    sync::atomic::{AtomicU64, Ordering},
};

struct Scratch(PathBuf);

impl Scratch {
    fn new() -> Self {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let path = std::env::temp_dir().join(format!(
            "cydonia-designs-{}-{}",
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

fn held(runtime: &mut Runtime, scratch: &Scratch, id: &str) -> Design {
    runtime
        .designs()
        .read(scratch.0.clone(), id.into())
        .expect("held")
        .into()
}

#[test]
fn opening_a_project_lists_its_designs_and_a_write_is_emitted_and_saved() {
    let scratch = Scratch::new();
    let made = scratch.store().create_design("Settings").unwrap();
    let mut runtime = Runtime::load();
    runtime.open_project(scratch.0.clone());
    let listed = runtime.take().designs;
    let [Event::Listed(shelf)] = listed.as_slice() else {
        panic!("{listed:?}");
    };
    assert_eq!(shelf.designs[0].id, made.id);

    assert!(
        runtime
            .designs()
            .label(scratch.0.clone(), made.id.clone(), vec!["Review Me".into()])
    );
    let events = runtime.take().designs;
    let [Event::Changed { design, .. }] = events.as_slice() else {
        panic!("{events:?}");
    };
    assert_eq!(design.design.labels, ["review-me"]);

    runtime.settle_writes();
    let on_disk = scratch.store().design(&made.id).unwrap();
    assert_eq!(on_disk.labels, ["review-me"]);
    assert_eq!(Some(&on_disk.version), Some(&design.version));
}

/// An artboard's directory is there as soon as it is added, its revision is
/// read once its page is written, and removing it takes the directory too.
#[test]
fn an_artboard_is_added_with_its_directory_and_removed_with_it() {
    let scratch = Scratch::new();
    let mut runtime = Runtime::load();
    runtime.open_project(scratch.0.clone());
    let path = scratch.0.clone();
    let made = runtime
        .designs()
        .create(path.clone(), "Settings".into())
        .unwrap();
    runtime.take();

    let artboard = runtime
        .designs()
        .add_artboard(
            path.clone(),
            made.id.clone(),
            "Account".into(),
            Some(Cell { row: 1, column: 0 }),
        )
        .unwrap();
    let dir = scratch
        .store()
        .design_dir(&made.id)
        .unwrap()
        .join(&artboard.id);
    assert!(dir.is_dir());
    let events = runtime.take().designs;
    let [Event::Changed { design, .. }] = events.as_slice() else {
        panic!("{events:?}");
    };
    let design = Design::from(design.clone());
    assert_eq!(design.artboards[0].id, artboard.id);
    assert_eq!(design.cells(), [Cell { row: 1, column: 0 }]);

    std::fs::write(
        dir.join(artboard.path().file_name().unwrap()),
        "<h1>Account</h1>",
    )
    .unwrap();
    assert!(
        runtime
            .designs()
            .load_revisions(path.clone(), made.id.clone())
    );
    let read = held(&mut runtime, &scratch, &made.id);
    assert!(read.revisions_loaded);
    assert!(read.artboards[0].revision.is_some());
    runtime.settle_writes();
    assert_eq!(scratch.store().design(&made.id).unwrap().artboards.len(), 1);

    runtime
        .designs()
        .remove_artboard(path.clone(), made.id.clone(), artboard.id.clone())
        .unwrap();
    assert!(held(&mut runtime, &scratch, &made.id).artboards.is_empty());
    runtime.settle_writes();
    assert!(!dir.exists());
    assert!(
        scratch
            .store()
            .design(&made.id)
            .unwrap()
            .artboards
            .is_empty()
    );
    let gone = runtime
        .designs()
        .remove_artboard(path, made.id.clone(), artboard.id);
    assert!(gone.is_err());
}

#[test]
fn a_write_over_another_writers_save_lands_on_top_of_it() {
    let scratch = Scratch::new();
    let mut runtime = Runtime::load();
    runtime.open_project(scratch.0.clone());
    let made = runtime
        .designs()
        .create(scratch.0.clone(), "Settings".into())
        .unwrap();
    runtime.settle_writes();
    runtime.take();

    let other = scratch.store();
    let mut theirs = other.design(&made.id).unwrap();
    other.add_design_artboard(&mut theirs, "Theirs").unwrap();

    assert!(
        runtime
            .designs()
            .rename(scratch.0.clone(), made.id.clone(), "Mine".into())
    );
    runtime.settle_writes();

    let on_disk = other.design(&made.id).unwrap();
    assert_eq!(on_disk.title, "Mine");
    assert_eq!(on_disk.artboards[0].title, "Theirs");
    let events = runtime.take().designs;
    let Some(Event::Read { design, .. }) = events.last() else {
        panic!("{events:?}");
    };
    assert_eq!(design.version, on_disk.version);
    let read = held(&mut runtime, &scratch, &made.id);
    assert_eq!((read.title.as_str(), read.artboards.len()), ("Mine", 1));
}

/// A read off disk takes the designs the paths name, and reads the
/// revisions of those shown.
#[test]
fn a_reload_reads_the_revisions_of_the_shown_designs_it_names() {
    let scratch = Scratch::new();
    let store = scratch.store();
    let designs = ["First", "Second", "Closed"].map(|title| {
        let mut design = store.create_design(title).unwrap();
        let artboard = store.add_design_artboard(&mut design, title).unwrap();
        let file = store.design_dir(&design.id).unwrap().join(artboard.path());
        std::fs::write(&file, title).unwrap();
        (design.id, file)
    });
    let mut runtime = Runtime::load();
    runtime.open_project(scratch.0.clone());
    let shown = vec![designs[0].0.clone(), designs[1].0.clone()];
    runtime
        .designs()
        .reload(scratch.0.clone(), None, shown.clone());
    runtime.settle_writes();
    let revision = |runtime: &mut Runtime, at: usize| {
        let design = held(runtime, &scratch, &designs[at].0);
        (
            design.revisions_loaded,
            design.artboards[0].revision.clone(),
        )
    };
    let (first, second) = (revision(&mut runtime, 0), revision(&mut runtime, 1));
    assert!(first.1.is_some() && second.1.is_some());
    assert!(!revision(&mut runtime, 2).0);

    for (_, file) in &designs {
        std::fs::write(file, "A rewritten artboard with a different size").unwrap();
    }
    let changed = [0, 2]
        .map(|at| {
            designs[at]
                .1
                .strip_prefix(scratch.0.join(".cydonia"))
                .unwrap()
                .to_path_buf()
        })
        .to_vec();
    runtime
        .designs()
        .reload(scratch.0.clone(), Some(changed), shown);
    runtime.settle_writes();

    assert_ne!(revision(&mut runtime, 0), first);
    assert_eq!(revision(&mut runtime, 1), second);
    assert!(!revision(&mut runtime, 2).0);
}

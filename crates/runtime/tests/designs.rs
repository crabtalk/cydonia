use artifact::{
    design::{Cell, Design},
    project::Project as _,
    testing::Scratch,
};
use cydonia_runtime::Runtime;
use protocol::{design::Event, designs::Handler as _, projects::Handler as _};

fn held(runtime: &mut Runtime, scratch: &Scratch, id: &str) -> Design {
    runtime
        .designs()
        .read(scratch.path().to_path_buf(), id.into())
        .expect("held")
        .into()
}

#[test]
fn opening_a_project_lists_its_designs_and_a_write_is_emitted_and_saved() {
    let scratch = Scratch::new("designs");
    let made = scratch.store().create_design("Settings").unwrap();
    let mut runtime = Runtime::load();
    runtime.open_project(scratch.path().to_path_buf());
    let listed = runtime.take().designs;
    let [Event::Listed(shelf)] = listed.as_slice() else {
        panic!("{listed:?}");
    };
    assert_eq!(shelf.designs[0].id, made.id);

    assert!(runtime.designs().label(
        scratch.path().to_path_buf(),
        made.id.clone(),
        vec!["Review Me".into()]
    ));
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
    let scratch = Scratch::new("designs");
    let mut runtime = Runtime::load();
    runtime.open_project(scratch.path().to_path_buf());
    let path = scratch.path().to_path_buf();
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

/// A copy of an artboard lands in the other design under its title, at the
/// cell asked for, with the source's files in its own directory.
#[test]
fn an_artboard_is_copied_into_another_design_with_its_files() {
    let scratch = Scratch::new("designs");
    let mut runtime = Runtime::load();
    runtime.open_project(scratch.path().to_path_buf());
    let path = scratch.path().to_path_buf();
    let from = runtime
        .designs()
        .create(path.clone(), "Settings".into())
        .unwrap();
    let into = runtime
        .designs()
        .create(path.clone(), "Onboarding".into())
        .unwrap();
    let artboard = runtime
        .designs()
        .add_artboard(path.clone(), from.id.clone(), "Account".into(), None)
        .unwrap();
    let source = scratch
        .store()
        .design_dir(&from.id)
        .unwrap()
        .join(&artboard.id);
    let page = artboard.path().file_name().unwrap().to_owned();
    std::fs::write(source.join(&page), "<h1>Account</h1>").unwrap();
    std::fs::write(source.join("cover.png"), b"png").unwrap();
    runtime.take();

    let cell = Cell { row: 2, column: 1 };
    let copy = runtime
        .designs()
        .copy_artboard(
            path.clone(),
            from.id.clone(),
            artboard.id.clone(),
            path.clone(),
            into.id.clone(),
            Some(cell),
        )
        .unwrap();
    assert_ne!(copy.id, artboard.id);
    let held = held(&mut runtime, &scratch, &into.id);
    assert_eq!(held.artboards[0].id, copy.id);
    assert_eq!(held.artboards[0].title, "Account");
    assert_eq!(held.cells(), [cell]);

    runtime.settle_writes();
    let target = scratch.store().design_dir(&into.id).unwrap().join(&copy.id);
    assert_eq!(
        std::fs::read_to_string(target.join(&page)).unwrap(),
        "<h1>Account</h1>"
    );
    assert_eq!(std::fs::read(target.join("cover.png")).unwrap(), b"png");
    assert!(source.join(&page).is_file());

    let missing = runtime.designs().copy_artboard(
        path.clone(),
        from.id.clone(),
        "0".into(),
        path,
        into.id,
        None,
    );
    assert!(missing.is_err());
}

#[test]
fn a_write_over_another_writers_save_lands_on_top_of_it() {
    let scratch = Scratch::new("designs");
    let mut runtime = Runtime::load();
    runtime.open_project(scratch.path().to_path_buf());
    let made = runtime
        .designs()
        .create(scratch.path().to_path_buf(), "Settings".into())
        .unwrap();
    runtime.settle_writes();
    runtime.take();

    let other = scratch.store();
    let mut theirs = other.design(&made.id).unwrap();
    other.add_design_artboard(&mut theirs, "Theirs").unwrap();

    assert!(
        runtime
            .designs()
            .rename(scratch.path().to_path_buf(), made.id.clone(), "Mine".into())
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
    let scratch = Scratch::new("designs");
    let store = scratch.store();
    let designs = ["First", "Second", "Closed"].map(|title| {
        let mut design = store.create_design(title).unwrap();
        let artboard = store.add_design_artboard(&mut design, title).unwrap();
        let file = store.design_dir(&design.id).unwrap().join(artboard.path());
        std::fs::write(&file, title).unwrap();
        (design.id, file)
    });
    let mut runtime = Runtime::load();
    runtime.open_project(scratch.path().to_path_buf());
    let shown = vec![designs[0].0.clone(), designs[1].0.clone()];
    runtime
        .designs()
        .reload(scratch.path().to_path_buf(), None, shown.clone());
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
                .strip_prefix(scratch.path().join(".cydonia"))
                .unwrap()
                .to_path_buf()
        })
        .to_vec();
    runtime
        .designs()
        .reload(scratch.path().to_path_buf(), Some(changed), shown);
    runtime.settle_writes();

    assert_ne!(revision(&mut runtime, 0), first);
    assert_eq!(revision(&mut runtime, 1), second);
    assert!(!revision(&mut runtime, 2).0);
}

/// A speaker note is saved with its artboard and goes with a copy of it.
#[test]
fn a_speaker_note_is_saved_and_copied() {
    let scratch = Scratch::new("designs-note");
    let mut runtime = Runtime::load();
    runtime.open_project(scratch.path().to_path_buf());
    let path = scratch.path().to_path_buf();
    let made = runtime
        .designs()
        .create(path.clone(), "Talk".into())
        .unwrap();
    let first = runtime
        .designs()
        .add_artboard(path.clone(), made.id.clone(), "Opening".into(), None)
        .unwrap();
    let noted = |runtime: &mut Runtime, artboard: &str| {
        runtime.designs().set_note(
            path.clone(),
            made.id.clone(),
            artboard.into(),
            "Welcome.\nThen start.".into(),
        )
    };
    assert!(noted(&mut runtime, &first.id));
    assert!(!noted(&mut runtime, "gone"));
    runtime
        .designs()
        .copy_artboard(
            path.clone(),
            made.id.clone(),
            first.id,
            path.clone(),
            made.id.clone(),
            None,
        )
        .unwrap();

    runtime.settle_writes();
    let notes: Vec<_> = scratch
        .store()
        .design(&made.id)
        .unwrap()
        .artboards
        .into_iter()
        .map(|artboard| artboard.note)
        .collect();
    assert_eq!(notes, ["Welcome.\nThen start."; 2]);
}

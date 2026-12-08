use artifact::{
    project::{Project as _, fs},
    testing::Scratch,
};
use cydonia_runtime::{Runtime, welcome};
use protocol::{
    project::{Event, Project},
    projects::Handler as _,
};
use std::{collections::BTreeSet, path::Path};

/// Every file of the checked-in project, by its path under `.cydonia/`, but
/// its databases and its ignore file.
fn checked_in(dir: &Path, prefix: &str, found: &mut BTreeSet<String>) {
    for entry in std::fs::read_dir(dir).expect("welcome content").flatten() {
        let path = entry.path();
        let Some(name) = path.file_name().and_then(|name| name.to_str()) else {
            continue;
        };
        let name = match prefix.is_empty() {
            true => name.to_string(),
            false => format!("{prefix}/{name}"),
        };
        if path.is_dir() {
            checked_in(&path, &name, found);
        } else if !name.ends_with(".db") && !name.ends_with(".gitignore") {
            found.insert(name);
        }
    }
}

#[test]
fn the_seed_holds_every_file_of_the_checked_in_project() {
    let source = Path::new(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/assets/welcome/.cydonia"
    ));
    let mut found = BTreeSet::new();
    checked_in(source, "", &mut found);
    let listed: BTreeSet<String> = welcome::files().map(|(name, _)| name.to_string()).collect();
    assert_eq!(found, listed);
}

#[test]
fn opening_the_welcome_project_writes_it_in_reading_order_and_opens_it() {
    let scratch = Scratch::new("welcome");
    let root = scratch.path().join("welcome");
    let mut runtime = Runtime::load();

    runtime.open_welcome(root.clone());
    assert!(runtime.take().projects.is_empty());
    runtime.settle_writes();
    runtime.poll();
    assert_eq!(
        runtime.take().projects,
        vec![Event::Opened(Project::new(root.clone()))]
    );

    let store = fs::Project::new(&root);
    let articles = store.articles();
    let titles: Vec<&str> = articles
        .iter()
        .map(|article| article.title.as_str())
        .collect();
    assert_eq!(titles, ["Start here", "Writing in Cydonia"]);
    assert_eq!(articles[0].id, welcome::landing());

    let boards = store.boards();
    let board = boards.first().expect("the welcome board");
    assert_eq!(board.name, "Getting started");
    assert!(board.touched < articles[1].touched);

    let ignore = std::fs::read_to_string(root.join(".cydonia/.gitignore")).expect("ignore file");
    assert_eq!(ignore, "*\n");
}

#[test]
fn a_directory_already_there_is_opened_as_it_is() {
    let scratch = Scratch::new("welcome");
    let mut runtime = Runtime::load();

    runtime.open_welcome(scratch.path().to_path_buf());
    assert_eq!(
        runtime.take().projects,
        vec![Event::Opened(Project::new(scratch.path().to_path_buf()))]
    );
    assert!(!scratch.path().join(".cydonia").exists());
}

#[test]
fn a_welcome_project_that_cannot_be_written_opens_nothing() {
    let scratch = Scratch::new("welcome");
    let file = scratch.path().join("file");
    std::fs::write(&file, "").unwrap();
    let mut runtime = Runtime::load();

    runtime.open_welcome(file.join("welcome"));
    runtime.settle_writes();
    runtime.poll();
    assert!(runtime.take().projects.is_empty());
}

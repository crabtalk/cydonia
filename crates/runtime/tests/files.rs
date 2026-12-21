//! The files handler: what it answers about a directory, a repository, the
//! agents' skills and a file's bytes, what its watch reports, and the hashes
//! a track reports.

use artifact::testing::Scratch;
use cydonia_runtime::Runtime;
use protocol::{
    file::{Area, Chunk, Event, Hashed},
    files::Handler as _,
};
use skills::Harness;
use std::{
    fs,
    path::{Path, PathBuf},
    process::Command,
    time::{Duration, Instant},
};

/// A scratch directory under the system's temporary directory, gone when the
/// test ends.
/// A [`Scratch`] by its canonical path, as the runtime answers with it.
struct Dir {
    path: PathBuf,
    _held: Scratch,
}

impl Dir {
    fn new(name: &str) -> Self {
        let held = Scratch::new(name);
        Self {
            path: held.path().canonicalize().unwrap(),
            _held: held,
        }
    }

    fn write(&self, path: &str, text: &str) {
        let path = self.path.join(path);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, text).unwrap();
    }

    fn git(&self, args: &[&str]) {
        let output = Command::new("git")
            .arg("-C")
            .arg(&self.path)
            .args(args)
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .output()
            .unwrap();
        assert!(output.status.success(), "{args:?}");
    }
}

/// What the files thread answered so far, once it has run all it was asked.
fn answers(runtime: &mut Runtime) -> Vec<Event> {
    runtime.settle_files();
    runtime.settle_writes();
    runtime.poll();
    runtime.take().files
}

#[test]
fn a_repository_answers_its_status_and_a_change_its_patch() {
    let repo = Dir::new("status");
    repo.git(&["init", "-b", "main"]);
    repo.write("tracked", "before\n");
    repo.git(&["add", "tracked"]);
    repo.git(&[
        "-c",
        "user.name=t",
        "-c",
        "user.email=t@example.invalid",
        "commit",
        "-m",
        "fixture",
    ]);
    repo.write("tracked", "after\n");
    let mut runtime = Runtime::load();
    runtime.status(repo.path.join("."), 7);
    let [
        Event::Status {
            ticket: 7,
            repository: Ok(Some(repository)),
        },
    ] = &answers(&mut runtime)[..]
    else {
        panic!("no status answered");
    };
    assert_eq!(repository.root, repo.path);
    let change = repository.files[0].clone();
    assert_eq!((change.area, change.status), (Area::Unstaged, 'M'));
    runtime.diff(repository.root.clone(), change, true, 8);
    let [
        Event::Diff {
            ticket: 8,
            diff: Ok(diff),
        },
    ] = &answers(&mut runtime)[..]
    else {
        panic!("no diff answered");
    };
    assert!(diff.patch.contains("-before\n+after"));
    assert_eq!(diff.old.as_deref(), Some("before\n"));
    assert_eq!(diff.new.as_deref(), Some("after\n"));
}

#[test]
fn a_directory_outside_a_repository_has_no_status() {
    let plain = Dir::new("plain");
    let mut runtime = Runtime::load();
    runtime.status(plain.path.clone(), 1);
    assert!(matches!(
        &answers(&mut runtime)[..],
        [Event::Status {
            ticket: 1,
            repository: Ok(None)
        }]
    ));
}

#[test]
fn a_tree_lists_directories_first_and_only_the_expanded_ones() {
    let tree = Dir::new("tree");
    tree.write("README.md", "# Project");
    tree.write("src/ui/view.rs", "fn main() {}");
    let mut runtime = Runtime::load();
    runtime.tree(tree.path.clone(), Vec::new(), String::new(), 1);
    runtime.tree(
        tree.path.clone(),
        vec![tree.path.join("src"), tree.path.join("src/ui")],
        String::new(),
        2,
    );
    runtime.tree(tree.path.clone(), Vec::new(), "VIEW".into(), 3);
    let answered = answers(&mut runtime);
    let listed = |ticket: u64| -> Vec<(PathBuf, bool, usize)> {
        answered
            .iter()
            .find_map(|event| match event {
                Event::Tree {
                    ticket: asked,
                    tree,
                } if *asked == ticket => Some(
                    tree.as_ref()
                        .unwrap()
                        .entries
                        .iter()
                        .map(|entry| (entry.path.clone(), entry.directory, entry.depth))
                        .collect(),
                ),
                _ => None,
            })
            .unwrap()
    };
    assert_eq!(
        listed(1),
        [
            (tree.path.join("src"), true, 0),
            (tree.path.join("README.md"), false, 0)
        ]
    );
    assert_eq!(listed(2).len(), 4);
    assert_eq!(listed(2)[2], (tree.path.join("src/ui/view.rs"), false, 2));
    assert_eq!(listed(3), [(tree.path.join("src/ui/view.rs"), false, 0)]);
}

#[cfg(unix)]
#[test]
fn a_tree_never_follows_a_link_to_a_directory() {
    let tree = Dir::new("link");
    tree.write("src/view.rs", "");
    std::os::unix::fs::symlink(&tree.path, tree.path.join("loop")).unwrap();
    let mut runtime = Runtime::load();
    runtime.tree(tree.path.clone(), Vec::new(), "view".into(), 1);
    let [
        Event::Tree {
            tree: Ok(listed), ..
        },
    ] = &answers(&mut runtime)[..]
    else {
        panic!("no tree answered");
    };
    assert_eq!(listed.entries.len(), 1);
}

/// Poll until a change under `root` is reported, or a few seconds pass.
fn changed(runtime: &mut Runtime, root: &Path) -> Option<Vec<PathBuf>> {
    let until = Instant::now() + Duration::from_secs(5);
    while Instant::now() < until {
        runtime.poll();
        let paths: Vec<PathBuf> = runtime
            .take()
            .files
            .into_iter()
            .filter_map(|event| match event {
                Event::Changed { root: at, paths } if at == root => Some(paths),
                _ => None,
            })
            .flatten()
            .collect();
        if !paths.is_empty() {
            return Some(paths);
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    None
}

#[test]
fn a_watch_reports_changes_outside_cydonia_until_it_is_let_go() {
    let project = Dir::new("watch");
    fs::create_dir_all(project.path.join(".cydonia")).unwrap();
    let mut runtime = Runtime::load();
    runtime.watch(project.path.clone());
    runtime.watch(project.path.clone());
    assert_eq!(
        protocol::files::Handler::snapshot(&mut runtime).watched,
        std::slice::from_ref(&project.path)
    );
    // Let the watcher settle before writing.
    std::thread::sleep(Duration::from_millis(200));
    project.write(".cydonia/own.json", "{}");
    project.write("src/main.rs", "fn main() {}");
    let paths = changed(&mut runtime, &project.path).expect("no change reported");
    assert!(
        paths
            .iter()
            .all(|path| !path.starts_with(project.path.join(".cydonia")))
    );
    runtime.unwatch(project.path.clone());
    assert_eq!(
        protocol::files::Handler::snapshot(&mut runtime)
            .watched
            .len(),
        1
    );
    runtime.unwatch(project.path.clone());
    assert!(
        protocol::files::Handler::snapshot(&mut runtime)
            .watched
            .is_empty()
    );
}

#[test]
fn a_skill_switched_off_and_on_again_is_listed_so() {
    let scratch = Dir::new("skills");
    // Safety: nextest runs each test in a process of its own, and this is
    // before the runtime starts a thread.
    unsafe {
        std::env::set_var("HOME", scratch.path.join("home"));
        std::env::set_var("CLAUDE_CONFIG_DIR", scratch.path.join("home/.claude"));
    }
    scratch.write(
        "home/.claude/skills/mine/SKILL.md",
        "---\nname: mine\ndescription: Mine.\n---\n",
    );
    let project = scratch.path.join("project");
    fs::create_dir_all(&project).unwrap();
    let mut runtime = Runtime::load();
    let scan = |runtime: &mut Runtime, ticket: u64| {
        runtime.skills(vec![Harness::Claude], vec![project.clone()], ticket);
        match &answers(runtime)[..] {
            [Event::Skills { skills, .. }] => skills.clone(),
            _ => panic!("no skills answered"),
        }
    };
    let skills = scan(&mut runtime, 1);
    let skill = skills
        .iter()
        .find(|skill| skill.name == "mine")
        .unwrap()
        .clone();
    assert!(skill.enabled);
    runtime.switch_skill(skill.clone(), false, 2);
    assert!(matches!(
        &answers(&mut runtime)[..],
        [Event::Switched {
            ticket: 2,
            result: Ok(())
        }]
    ));
    assert!(
        !scan(&mut runtime, 3)
            .iter()
            .any(|skill| skill.name == "mine" && skill.enabled)
    );
    runtime.switch_skill(skill, true, 4);
    assert!(matches!(
        &answers(&mut runtime)[..],
        [Event::Switched {
            ticket: 4,
            result: Ok(())
        }]
    ));
    assert!(
        scan(&mut runtime, 5)
            .iter()
            .any(|skill| skill.name == "mine" && skill.enabled)
    );
}

/// Poll until the files under `path` are reported, or a few seconds pass.
fn hashed(runtime: &mut Runtime, path: &Path) -> Option<Vec<Hashed>> {
    let until = Instant::now() + Duration::from_secs(5);
    while Instant::now() < until {
        runtime.settle_files();
        runtime.poll();
        let found = runtime
            .take()
            .files
            .into_iter()
            .filter_map(|event| match event {
                Event::Hashed { path: at, files } if at == path => Some(files),
                _ => None,
            })
            .next_back();
        if found.is_some() {
            return found;
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    None
}

#[test]
fn a_track_reports_each_files_hash_and_a_change_reports_a_new_one() {
    let project = Dir::new("track");
    project.write("assets/a.png", "one");
    project.write("assets/deep/b.png", "two");
    let assets = project.path.join("assets");
    let mut runtime = Runtime::load();
    runtime.track(assets.clone());
    let files = hashed(&mut runtime, &assets).expect("tracked");
    let listed: Vec<(PathBuf, u64, String)> = files
        .iter()
        .map(|file| (file.path.clone(), file.size, file.hash.clone()))
        .collect();
    assert_eq!(
        listed,
        vec![
            (assets.join("a.png"), 3, artifact::project::version(b"one")),
            (
                assets.join("deep/b.png"),
                3,
                artifact::project::version(b"two")
            ),
        ]
    );
    let snapshot = protocol::files::Handler::snapshot(&mut runtime);
    assert_eq!(snapshot.tracked, vec![(assets.clone(), files)]);

    // Let the watcher settle before writing.
    std::thread::sleep(Duration::from_millis(200));
    project.write("assets/a.png", "three!");
    let changed = until_hash(
        &mut runtime,
        &assets,
        &artifact::project::version(b"three!"),
    );
    assert!(changed, "the change was hashed");

    runtime.untrack(assets.clone());
    assert!(
        protocol::files::Handler::snapshot(&mut runtime)
            .tracked
            .is_empty()
    );
}

/// Poll until `path`'s files are reported holding `hash`.
fn until_hash(runtime: &mut Runtime, path: &Path, hash: &str) -> bool {
    let until = Instant::now() + Duration::from_secs(5);
    while Instant::now() < until {
        if hashed(runtime, path).is_some_and(|files| files.iter().any(|file| file.hash == hash)) {
            return true;
        }
    }
    false
}

#[test]
fn a_read_answers_a_files_bytes_from_an_offset_with_its_length() {
    let project = Dir::new("read");
    project.write("picture.png", "0123456789");
    let mut runtime = Runtime::load();
    runtime.read(project.path.join("picture.png"), 4, 3);
    let read = answers(&mut runtime)
        .into_iter()
        .find_map(|event| match event {
            Event::Read { ticket: 3, read } => Some(read),
            _ => None,
        })
        .expect("answered");
    assert_eq!(
        read,
        Ok(Chunk {
            bytes: b"456789".to_vec(),
            total: 10
        })
    );
}

#[test]
fn a_write_over_a_file_that_changed_is_refused() {
    let project = Dir::new("write");
    let path = project.path.join("notes/a.md");
    let mut runtime = Runtime::load();
    let written = |runtime: &mut Runtime, ticket| {
        answers(runtime)
            .into_iter()
            .find_map(|event| match event {
                Event::Written { ticket: at, result } if at == ticket => Some(result),
                _ => None,
            })
            .expect("answered")
    };
    runtime.write(path.clone(), b"first".to_vec(), None, 1);
    assert_eq!(written(&mut runtime, 1), Ok(()));
    let first = artifact::project::version_of(&b"first"[..]).unwrap();
    runtime.write(path.clone(), b"second".to_vec(), Some(first.clone()), 2);
    assert_eq!(written(&mut runtime, 2), Ok(()));
    runtime.write(path.clone(), b"third".to_vec(), Some(first), 3);
    assert!(written(&mut runtime, 3).is_err());
    assert_eq!(fs::read(&path).unwrap(), b"second");
}

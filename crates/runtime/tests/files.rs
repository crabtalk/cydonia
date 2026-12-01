//! The files handler: what it answers about a directory, a repository and the
//! agents' skills, and what its watch reports.

use cydonia_runtime::Runtime;
use protocol::{
    file::{Area, Event},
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
struct Scratch(PathBuf);

impl Scratch {
    fn new(name: &str) -> Self {
        let path =
            std::env::temp_dir().join(format!("cydonia-files-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&path);
        fs::create_dir_all(&path).unwrap();
        Self(path.canonicalize().unwrap())
    }

    fn write(&self, path: &str, text: &str) {
        let path = self.0.join(path);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, text).unwrap();
    }

    fn git(&self, args: &[&str]) {
        let output = Command::new("git")
            .arg("-C")
            .arg(&self.0)
            .args(args)
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .output()
            .unwrap();
        assert!(output.status.success(), "{args:?}");
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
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
    let repo = Scratch::new("status");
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
    runtime.status(repo.0.join("."), 7);
    let [
        Event::Status {
            ticket: 7,
            repository: Ok(Some(repository)),
        },
    ] = &answers(&mut runtime)[..]
    else {
        panic!("no status answered");
    };
    assert_eq!(repository.root, repo.0);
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
    let plain = Scratch::new("plain");
    let mut runtime = Runtime::load();
    runtime.status(plain.0.clone(), 1);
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
    let tree = Scratch::new("tree");
    tree.write("README.md", "# Project");
    tree.write("src/ui/view.rs", "fn main() {}");
    let mut runtime = Runtime::load();
    runtime.tree(tree.0.clone(), Vec::new(), String::new(), 1);
    runtime.tree(
        tree.0.clone(),
        vec![tree.0.join("src"), tree.0.join("src/ui")],
        String::new(),
        2,
    );
    runtime.tree(tree.0.clone(), Vec::new(), "VIEW".into(), 3);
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
            (tree.0.join("src"), true, 0),
            (tree.0.join("README.md"), false, 0)
        ]
    );
    assert_eq!(listed(2).len(), 4);
    assert_eq!(listed(2)[2], (tree.0.join("src/ui/view.rs"), false, 2));
    assert_eq!(listed(3), [(tree.0.join("src/ui/view.rs"), false, 0)]);
}

#[cfg(unix)]
#[test]
fn a_tree_never_follows_a_link_to_a_directory() {
    let tree = Scratch::new("link");
    tree.write("src/view.rs", "");
    std::os::unix::fs::symlink(&tree.0, tree.0.join("loop")).unwrap();
    let mut runtime = Runtime::load();
    runtime.tree(tree.0.clone(), Vec::new(), "view".into(), 1);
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
    let project = Scratch::new("watch");
    fs::create_dir_all(project.0.join(".cydonia")).unwrap();
    let mut runtime = Runtime::load();
    runtime.watch(project.0.clone());
    runtime.watch(project.0.clone());
    assert_eq!(
        protocol::files::Handler::snapshot(&mut runtime),
        std::slice::from_ref(&project.0)
    );
    // Let the watcher settle before writing.
    std::thread::sleep(Duration::from_millis(200));
    project.write(".cydonia/own.json", "{}");
    project.write("src/main.rs", "fn main() {}");
    let paths = changed(&mut runtime, &project.0).expect("no change reported");
    assert!(
        paths
            .iter()
            .all(|path| !path.starts_with(project.0.join(".cydonia")))
    );
    runtime.unwatch(project.0.clone());
    assert_eq!(protocol::files::Handler::snapshot(&mut runtime).len(), 1);
    runtime.unwatch(project.0.clone());
    assert!(protocol::files::Handler::snapshot(&mut runtime).is_empty());
}

#[test]
fn a_skill_switched_off_and_on_again_is_listed_so() {
    let scratch = Scratch::new("skills");
    // Safety: nextest runs each test in a process of its own, and this is
    // before the runtime starts a thread.
    unsafe {
        std::env::set_var("HOME", scratch.0.join("home"));
        std::env::set_var("CLAUDE_CONFIG_DIR", scratch.0.join("home/.claude"));
    }
    scratch.write(
        "home/.claude/skills/mine/SKILL.md",
        "---\nname: mine\ndescription: Mine.\n---\n",
    );
    let project = scratch.0.join("project");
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

use super::*;
use std::sync::atomic::{AtomicUsize, Ordering};
struct Tree(PathBuf);
impl Tree {
    fn new() -> Self {
        static NEXT: AtomicUsize = AtomicUsize::new(0);
        let root = std::env::temp_dir().join(format!(
            "cydonia-files-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        std::fs::create_dir_all(root.join("src/ui")).unwrap();
        std::fs::write(root.join("README.md"), "# Project").unwrap();
        std::fs::write(root.join("src/ui/view.rs"), "fn main() {}").unwrap();
        Self(root)
    }
}
impl Drop for Tree {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// The same tree as [`Tree`], held in a [`disk::Memory`] the app reads.
fn held(cx: &mut gpui::TestAppContext) -> (PathBuf, std::sync::Arc<disk::Memory>) {
    let root = PathBuf::from("/project");
    let memory = std::sync::Arc::new(disk::Memory::default());
    memory.write(&root.join("README.md"), b"# Project");
    memory.write(&root.join("src/ui/view.rs"), b"fn main() {}");
    let files: std::sync::Arc<dyn disk::Files> = memory.clone();
    cx.update(|cx| <dyn disk::Files>::install(files, cx));
    (root, memory)
}

#[test]
fn starts_at_root_and_only_expands_requested_folders() {
    let tree = Tree::new();
    let (rows, truncated) = scan(&disk::Disk, &tree.0, &HashSet::new(), "").unwrap();
    assert!(!truncated);
    assert_eq!(rows.len(), 2);
    assert_eq!(rows[0].path, tree.0.join("src"));
    assert!(rows[0].directory);
    assert_eq!(rows[1].path, tree.0.join("README.md"));
    let expanded = HashSet::from([tree.0.join("src"), tree.0.join("src/ui")]);
    let (rows, _) = scan(&disk::Disk, &tree.0, &expanded, "").unwrap();
    assert_eq!(rows.len(), 4);
    assert_eq!(rows[2].path, tree.0.join("src/ui/view.rs"));
    assert_eq!(rows[2].depth, 2);
}

#[test]
fn filtering_finds_nested_files_without_expanding_folders() {
    let tree = Tree::new();
    let (rows, _) = scan(&disk::Disk, &tree.0, &HashSet::new(), "VIEW").unwrap();
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].path, tree.0.join("src/ui/view.rs"));
    assert_eq!(rows[0].depth, 0);
}

#[cfg(unix)]
#[test]
fn folder_symlinks_do_not_recurse_outside_the_project() {
    let tree = Tree::new();
    std::os::unix::fs::symlink(&tree.0, tree.0.join("loop")).unwrap();
    let (rows, _) = scan(&disk::Disk, &tree.0, &HashSet::new(), "view").unwrap();
    assert_eq!(rows.len(), 1);
}

#[gpui::test]
fn file_tree_renders_and_reveals_selected_file(cx: &mut gpui::TestAppContext) {
    let (root, _memory) = held(cx);
    cx.update(|cx| Theme::install(bezel::theme::Appearance::Light, cx));
    let window = cx.add_window(|_, cx| Files::new(root.clone(), cx));
    window
        .update(cx, |files, _, cx| {
            files.reveal(Some(root.join("src/ui/view.rs")), cx);
            assert!(files.expanded.contains(&root.join("src")));
            assert!(files.expanded.contains(&root.join("src/ui")));
        })
        .unwrap();
    let visual = gpui::VisualTestContext::from_window(window.into(), cx);
    visual.simulate_resize(gpui::size(px(220.), px(600.)));
    visual.run_until_parked();
}

#[gpui::test]
fn command_f_toggles_filter_and_clears_it_on_close(cx: &mut gpui::TestAppContext) {
    let (root, _memory) = held(cx);
    cx.update(|cx| {
        Theme::install(bezel::theme::Appearance::Light, cx);
        cx.bind_keys([gpui::KeyBinding::new("cmd-f", ToggleFilter, None)]);
    });
    let window = cx.add_window(|_, cx| Files::new(root.clone(), cx));
    window
        .update(cx, |files, window, cx| {
            assert!(!files.filter_open);
            window.focus(&files.focus_handle(cx), cx);
        })
        .unwrap();
    let mut visual = gpui::VisualTestContext::from_window(window.into(), cx);
    visual.simulate_resize(gpui::size(px(220.), px(600.)));
    visual.run_until_parked();
    visual.simulate_keystrokes("cmd-f");
    window
        .update(&mut visual, |files, window, cx| {
            assert!(files.filter_open);
            assert!(files.filter.focus_handle(cx).is_focused(window));
        })
        .unwrap();
    visual.simulate_input("view");
    visual.simulate_keystrokes("cmd-f");
    window
        .update(&mut visual, |files, window, _| {
            assert!(!files.filter_open);
            assert!(files.focus.is_focused(window));
        })
        .unwrap();
    window
        .update(&mut visual, |files, _, cx| {
            assert!(files.filter.read(cx).content().is_empty())
        })
        .unwrap();
}

#[gpui::test]
fn a_file_written_into_a_shown_folder_is_listed(cx: &mut gpui::TestAppContext) {
    let (root, memory) = held(cx);
    let tree = cx.new(|cx| Files::new(root.clone(), cx));
    cx.run_until_parked();
    let listed = |cx: &mut gpui::TestAppContext| {
        tree.read_with(cx, |tree, _| {
            tree.entries
                .iter()
                .map(|entry| entry.path.clone())
                .collect::<Vec<_>>()
        })
    };
    assert_eq!(listed(cx), vec![root.join("src"), root.join("README.md")]);

    memory.write(&root.join("NOTES.md"), b"notes");
    cx.executor()
        .advance_clock(std::time::Duration::from_secs(1));
    cx.run_until_parked();
    assert_eq!(
        listed(cx),
        vec![
            root.join("src"),
            root.join("NOTES.md"),
            root.join("README.md")
        ]
    );
}

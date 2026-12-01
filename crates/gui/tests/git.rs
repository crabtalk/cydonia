//! A change's preview, highlighted from the sources the runtime reads, in a
//! temporary repository.
use cydonia_gui::model::language::Grammars as _;
use protocol::file::{Change, Diff};
use runtime::git;
use std::{
    path::PathBuf,
    process::Command,
    sync::atomic::{AtomicU64, Ordering},
};

static NEXT: AtomicU64 = AtomicU64::new(0);
struct Repo(PathBuf);
impl Repo {
    fn new() -> Self {
        let path = std::env::temp_dir().join(format!(
            "cydonia-git-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        std::fs::create_dir_all(&path).unwrap();
        let repo = Self(path);
        repo.git(&["init", "-b", "main"]);
        repo.git(&["config", "user.name", "Git tests"]);
        repo.git(&["config", "user.email", "git-tests@example.invalid"]);
        repo.git(&["config", "commit.gpgsign", "false"]);
        repo.git(&["config", "core.autocrlf", "false"]);
        repo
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
        assert!(
            output.status.success(),
            "{args:?}: {}",
            String::from_utf8_lossy(&output.stderr)
        );
    }
    fn write(&self, path: &str, text: impl AsRef<[u8]>) {
        std::fs::write(self.0.join(path), text).unwrap();
    }
    fn commit(&self) {
        self.git(&["add", "--all"]);
        self.git(&["commit", "-m", "test: fixture"]);
    }
    fn files(&self) -> Vec<Change> {
        git::status(&self.0).unwrap().unwrap().files
    }
    fn diff(&self, file: &Change) -> Diff {
        git::diff(&self.0, file, true).unwrap()
    }
}
impl Drop for Repo {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

#[test]
fn syntax_uses_head_index_and_working_versions_and_reuses_unchanged_previews() {
    cydonia_gui::model::language::Here::paintable();
    syntax::grammars::install();
    use bezel::theme::HighlightKind;
    use cydonia_gui::model::git::{Kind, Preview};
    use std::sync::Arc;
    let repo = Repo::new();
    repo.write("file.rs", "/*\noriginal words\n*/\n");
    repo.commit();
    repo.write("file.rs", "fn main() {\n    let staged = 1;\n}\n");
    repo.git(&["add", "file.rs"]);
    repo.write("file.rs", "fn main() {\n    let working = \"value\";\n}\n");
    let files = repo.files();
    let staged = Preview::load(&files[0].path, repo.diff(&files[0]), Arc::default());
    let removed = staged
        .lines
        .iter()
        .find(|line| line.kind == Kind::Removed && line.text == "original words")
        .unwrap();
    assert!(
        removed
            .spans
            .iter()
            .any(|(_, kind)| *kind == HighlightKind::Comment)
    );
    let unstaged = Preview::load(&files[1].path, repo.diff(&files[1]), staged);
    let added = unstaged
        .lines
        .iter()
        .find(|line| line.kind == Kind::Added)
        .unwrap();
    assert!(
        added
            .spans
            .iter()
            .any(|(_, kind)| *kind == HighlightKind::String)
    );
    let cached = Preview::load(&files[1].path, repo.diff(&files[1]), unstaged.clone());
    assert!(Arc::ptr_eq(&unstaged, &cached));
}

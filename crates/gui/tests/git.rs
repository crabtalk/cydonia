//! A change's preview, highlighted from the sources the runtime reads, in a
//! temporary repository.
use cydonia_gui::model::language::Grammars as _;
use runtime::testing::Repo;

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
    let staged = Preview::load(&files[0].path, repo.diff(&files[0], true), Arc::default());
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
    let unstaged = Preview::load(&files[1].path, repo.diff(&files[1], true), staged);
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
    let cached = Preview::load(&files[1].path, repo.diff(&files[1], true), unstaged.clone());
    assert!(Arc::ptr_eq(&unstaged, &cached));
}

use artifact::{
    entry,
    kind::Kind,
    table::{ColType, Column, Home},
};
use protocol::{articles::Handler as _, tables::Handler as _};
use runtime::Runtime;
use serde_json::json;

struct Scratch(std::path::PathBuf);

impl Scratch {
    fn new(name: &str) -> Self {
        let path =
            std::env::temp_dir().join(format!("cydonia-entry-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&path);
        std::fs::create_dir_all(&path).unwrap();
        Self(path)
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

#[test]
fn app_and_agent_catalog_share_article_and_table_numbers() {
    let scratch = Scratch::new("catalog");
    let mut runtime = Runtime::load();
    let article = runtime
        .articles()
        .create(scratch.0.clone(), String::new(), String::new())
        .unwrap();
    let home = Home::Project(scratch.0.clone());
    let table = runtime
        .create_table(
            home.clone(),
            "Notes".into(),
            None,
            vec![Column {
                name: "text".into(),
                kind: ColType::Text,
            }],
        )
        .unwrap();
    assert_ne!(article.number, table.number);
    let row = json!({ "text": "hello" });
    runtime
        .insert_rows(
            home,
            table.key.clone(),
            vec![row.as_object().unwrap().clone()],
        )
        .unwrap();
    let catalog = entry::list(&scratch.0).unwrap();
    let found = catalog
        .iter()
        .find(|entry| entry.kind == Kind::Article)
        .unwrap();
    assert_eq!(Some(found.number), article.number);
    let found = catalog
        .iter()
        .find(|entry| entry.kind == Kind::Table)
        .unwrap();
    assert_eq!(Some(found.number), table.number);
    let content = entry::read(&scratch.0, found).unwrap();
    assert_eq!(content["rows"][0][0], "hello");
    runtime.articles().remove(scratch.0.clone(), article.id);
    runtime.settle_writes();
    assert_eq!(entry::list(&scratch.0).unwrap().len(), 1);
}

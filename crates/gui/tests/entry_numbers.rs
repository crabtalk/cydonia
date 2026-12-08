use artifact::{
    entry,
    kind::Kind,
    table::{ColType, Column, Home},
    testing::Scratch,
};
use protocol::{articles::Handler as _, tables::Handler as _};
use runtime::Runtime;
use serde_json::json;

#[test]
fn app_and_agent_catalog_share_article_and_table_numbers() {
    let scratch = Scratch::new("catalog");
    let mut runtime = Runtime::load();
    let article = runtime
        .articles()
        .create(scratch.path().to_path_buf(), String::new(), String::new())
        .unwrap();
    let home = Home::Project(scratch.path().to_path_buf());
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
    let catalog = entry::list(scratch.path()).unwrap();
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
    let content = entry::read(scratch.path(), found).unwrap();
    assert_eq!(content["rows"][0][0], "hello");
    runtime
        .articles()
        .remove(scratch.path().to_path_buf(), article.id);
    runtime.settle_writes();
    assert_eq!(entry::list(scratch.path()).unwrap().len(), 1);
}

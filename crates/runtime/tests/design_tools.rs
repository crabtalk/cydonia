use artifact::project::{Project as _, fs};
use serde_json::json;

#[test]
fn designs_have_stable_references_and_artboard_paths() {
    let scratch = crate::common::Scratch::new("design-review");
    let server = scratch.server();
    let root = scratch.path();
    let design = crate::common::structured(server.call(
        "design_add",
        json!({"title": "Settings"}),
        Some(root),
    ));
    let id = design["id"].as_str().unwrap();
    let named = format!("#{}", design["number"]);
    let artboard = crate::common::structured(server.call(
        "design_add_artboard",
        json!({"design": named, "title": "Account"}),
        Some(root),
    ));
    let index = root.join(artboard["path"].as_str().unwrap());
    std::fs::write(
        &index,
        "<link rel=stylesheet href=style.css><h1>Account</h1>",
    )
    .unwrap();
    let held = fs::Project::new(root).design(id).unwrap();
    assert!(!held.revisions_loaded);
    let read =
        crate::common::structured(server.call("design_read", json!({"design": named}), Some(root)));
    assert_eq!(read["viewport"], json!({"width": 1440, "height": 900}));
    assert_eq!(
        (
            read["artboards"][0]["row"].clone(),
            read["artboards"][0]["column"].clone()
        ),
        (json!(0), json!(0))
    );

    let variant = crate::common::structured(server.call(
        "design_add_artboard",
        json!({"design": named, "title": "Account, mobile", "row": 1, "column": 0}),
        Some(root),
    ));
    assert_eq!(
        (variant["row"].clone(), variant["column"].clone()),
        (json!(1), json!(0))
    );
    let moved = crate::common::structured(server.call(
        "design_move_artboard",
        json!({"design": named, "artboard": artboard["id"], "row": 1, "column": 0}),
        Some(root),
    ));
    let cells: Vec<_> = moved["artboards"]
        .as_array()
        .unwrap()
        .iter()
        .map(|artboard| (artboard["row"].clone(), artboard["column"].clone()))
        .collect();
    assert_eq!(cells, [(json!(1), json!(0)), (json!(1), json!(1))]);

    let entries = crate::common::structured(server.call("project_entries", json!({}), Some(root)));
    assert_eq!(entries["entries"][0]["kind"], "design");
    assert_eq!(entries["entries"][0]["number"], design["number"]);
}

/// An agent renames an artboard and removes one, files and all; an empty
/// title is refused.
#[test]
fn artboards_are_renamed_and_removed() {
    let scratch = crate::common::Scratch::new("design-artboard-edit");
    let server = scratch.server();
    let root = scratch.path();
    let design = crate::common::structured(server.call(
        "design_add",
        json!({"title": "Settings"}),
        Some(root),
    ));
    let named = format!("#{}", design["number"]);
    let add = |title: &str| {
        crate::common::structured(server.call(
            "design_add_artboard",
            json!({"design": named, "title": title}),
            Some(root),
        ))
    };
    let (account, billing) = (add("Account"), add("Billing"));

    let renamed = crate::common::structured(server.call(
        "design_rename_artboard",
        json!({"design": named, "artboard": account["id"], "title": " Profile "}),
        Some(root),
    ));
    assert_eq!(renamed["artboards"][0]["title"], "Profile");
    crate::common::refused(server.call(
        "design_rename_artboard",
        json!({"design": named, "artboard": account["id"], "title": "  "}),
        Some(root),
    ));

    let folder = root
        .join(billing["path"].as_str().unwrap())
        .parent()
        .unwrap()
        .to_path_buf();
    assert!(folder.is_dir());
    let removed = crate::common::structured(server.call(
        "design_remove_artboard",
        json!({"design": named, "artboard": billing["id"]}),
        Some(root),
    ));
    let left: Vec<_> = removed["artboards"]
        .as_array()
        .unwrap()
        .iter()
        .map(|artboard| artboard["title"].clone())
        .collect();
    assert_eq!(left, [json!("Profile")]);
    assert!(!folder.exists());
    crate::common::refused(server.call(
        "design_remove_artboard",
        json!({"design": named, "artboard": billing["id"]}),
        Some(root),
    ));
}

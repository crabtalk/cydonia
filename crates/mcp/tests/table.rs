mod common;

use common::Scratch;
use cydonia_mcp::{Server, tools::table};
use serde_json::json;
use std::sync::{Arc, atomic::AtomicBool};

#[test]
fn table_tools_respect_write_and_delete_switches() {
    let scratch = Scratch::new("table-permissions");
    let server = Server::new()
        .mount(&table::TOOLS)
        .writable(Arc::new(AtomicBool::new(false)));
    let request =
        serde_json::from_value(json!({"jsonrpc":"2.0","id":1,"method":"tools/list"})).unwrap();
    let listed = server
        .handle(&request, Some(scratch.path()))
        .unwrap()
        .result
        .unwrap();
    let offered: Vec<_> = listed["tools"]
        .as_array()
        .unwrap()
        .iter()
        .map(|tool| tool["name"].as_str().unwrap())
        .collect();
    assert_eq!(offered, ["table_list", "table_read", "table_query"]);
    assert!(
        server
            .call("table_create", json!({}), Some(scratch.path()))
            .is_err()
    );
    let server = Server::new().mount(&table::TOOLS);
    assert!(
        server
            .call("table_delete", json!({}), Some(scratch.path()))
            .is_err()
    );
}

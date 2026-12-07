//! The door, over a real socket: what it refuses, and what it answers.

mod common;

use common::{Rail, Scratch};
use cydonia_mcp::{Server, http, tools};
use std::{
    io::{Read as _, Write as _},
    net::TcpStream,
    sync::Arc,
};

/// The one check there is. A process running as this user can write every file
/// these tools write; a page in a browser cannot, and is the only caller a
/// loopback port lets in that could not otherwise get there.
#[test]
fn a_browser_is_turned_away() {
    let (_scratch, _runtime, url) = door("origin");
    let list = r#"{"jsonrpc":"2.0","id":1,"method":"tools/list"}"#;

    let refused = send(&url, list, &[("Origin", "https://example.com")]);
    assert!(refused.starts_with("HTTP/1.1 403"), "{refused}");

    let answer = send(&url, list, &[]);
    assert!(answer.starts_with("HTTP/1.1 200"), "{answer}");
    assert!(answer.contains("board_list"), "{answer}");
}

/// A notification is answered by not answering, which over HTTP is the status
/// that says so.
#[test]
fn a_notification_is_accepted_and_not_answered() {
    let (_scratch, _runtime, url) = door("accepted");
    let hello = r#"{"jsonrpc":"2.0","method":"notifications/initialized"}"#;
    let answer = send(&url, hello, &[]);
    assert!(answer.starts_with("HTTP/1.1 202"), "{answer}");
}

/// A call names its own project, and the door holds none.
#[test]
fn a_call_reaches_the_directory_it_names() {
    use artifact::project::Project as _;
    let (scratch, _runtime, url) = door("directory");
    let store = scratch.store();
    let made = store.create_article("x").expect("an article");
    let mut properties = store.properties(&made.id);
    properties.title = "Roadmap".to_owned();
    store
        .save_properties(&made.id, &properties)
        .expect("a title");
    let call = format!(
        r#"{{"jsonrpc":"2.0","id":1,"method":"tools/call","params":{{"name":"project_entries","arguments":{{"project":"{}"}}}}}}"#,
        scratch.path().display()
    );
    let answer = send(&url, &call, &[]);
    assert!(answer.contains("Roadmap"), "{answer}");
}

/// The GET half of Streamable HTTP is the server's own stream, and this one
/// pushes nothing.
#[test]
fn there_is_no_stream_to_open() {
    let (_scratch, _runtime, url) = door("no-stream");
    let answer = request(&url, "GET", "", &[]);
    assert!(answer.starts_with("HTTP/1.1 405"), "{answer}");
}

/// A door on a port the system picked, and the runtime holding it up — both
/// returned, because dropping either closes it.
fn door(name: &str) -> (Scratch, tokio::runtime::Runtime, String) {
    let scratch = Scratch::new(name);
    // A call reaches the projects cydonia has open, and over the socket there
    // is no binding to stand in for one.
    Rail::also(scratch.path());
    let runtime = tokio::runtime::Runtime::new().expect("a runtime");
    let server = Arc::new(
        Server::new()
            .mount(&tools::board::TOOLS)
            .mount(&tools::article::TOOLS)
            .mount(&tools::project::TOOLS),
    );
    let door = runtime
        .block_on(http::open_at(0, server))
        .expect("a free port");
    let url = door.url().to_owned();
    // Held by the runtime for the rest of the test: the listener lives in a
    // task, and letting the handle drop here would close it before the first
    // call.
    std::mem::forget(door);
    (scratch, runtime, url)
}

fn send(url: &str, body: &str, headers: &[(&str, &str)]) -> String {
    request(url, "POST", body, headers)
}

#[test]
fn an_external_client_can_discover_and_read_resources() {
    let runtime = tokio::runtime::Runtime::new().unwrap();
    let server = Arc::new(Server::new());
    let door = runtime.block_on(http::open_at(0, server)).unwrap();
    let list = send(
        door.url(),
        r#"{"jsonrpc":"2.0","id":1,"method":"resources/list"}"#,
        &[],
    );
    assert!(list.starts_with("HTTP/1.1 200"));
    assert!(list.contains("skill://markdown/SKILL.md"));
    let read = send(
        door.url(),
        r#"{"jsonrpc":"2.0","id":2,"method":"resources/read","params":{"uri":"skill://markdown/SKILL.md"}}"#,
        &[],
    );
    assert!(read.starts_with("HTTP/1.1 200"));
    assert!(read.contains("text/markdown"));
    assert!(read.contains("# Cydonia Markdown"));
}

/// One request, written by hand. A client here would be a dependency for the
/// sake of four lines of it.
fn request(url: &str, method: &str, body: &str, headers: &[(&str, &str)]) -> String {
    let rest = url.strip_prefix("http://").expect("a loopback url");
    let (authority, path) = rest.split_once('/').expect("a path");
    let mut stream = TcpStream::connect(authority).expect("the door");
    let mut request = format!(
        "{method} /{path} HTTP/1.1\r\nHost: {authority}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n",
        body.len()
    );
    for (name, value) in headers {
        request.push_str(&format!("{name}: {value}\r\n"));
    }
    request.push_str("\r\n");
    request.push_str(body);
    stream.write_all(request.as_bytes()).expect("the request");
    let mut answer = String::new();
    let _ = stream.read_to_string(&mut answer);
    answer
}

/// Something else on the pinned port is answered by taking the next one. A
/// second cydonia is the usual reason, and the first must not be what stops it
/// starting.
#[test]
fn a_taken_port_is_stepped_past() {
    let runtime = tokio::runtime::Runtime::new().expect("a runtime");
    let first = runtime
        .block_on(http::open(Arc::new(Server::new())))
        .expect("the pinned port, or one after it");
    let second = runtime
        .block_on(http::open(Arc::new(Server::new())))
        .expect("the one after that");
    assert_ne!(first.url(), second.url());
    assert!(
        first.url().starts_with("http://127.0.0.1:"),
        "{}",
        first.url()
    );
}

/// A caller opened in a project is told which on the way in, so it is never
/// asked for a directory — an argument a model has to supply is one it can
/// supply wrongly, about something already known here. Still offered, because
/// a session that cannot name a project cannot reach the one next to it.
#[test]
fn a_bound_caller_is_never_asked_for_its_project() {
    let scratch = Scratch::new("bound");
    Rail::also(scratch.path());
    let runtime = tokio::runtime::Runtime::new().expect("a runtime");
    let server = Arc::new(
        Server::new()
            .mount(&tools::article::TOOLS)
            .mount(&tools::project::TOOLS),
    );
    let door = runtime
        .block_on(http::open_at(0, server))
        .expect("a free port");
    let bound = http::encoded(scratch.path());
    let list = r#"{"jsonrpc":"2.0","id":1,"method":"tools/list"}"#;

    let articles = |tools: Vec<serde_json::Value>| -> Vec<serde_json::Value> {
        tools
            .into_iter()
            .filter(|tool| {
                tool["name"]
                    .as_str()
                    .is_some_and(|name| name.starts_with("article_"))
            })
            .collect()
    };
    let told = articles(listed(&send(door.url(), list, &[(http::PROJECT, &bound)])));
    let loose = articles(listed(&send(door.url(), list, &[])));
    for tool in told.iter().chain(&loose) {
        assert!(tool["inputSchema"]["properties"]["project"].is_object());
    }
    let asked = |tool: &serde_json::Value| {
        tool["inputSchema"]["required"]
            .as_array()
            .expect("a list")
            .iter()
            .any(|name| name == "project")
    };
    assert!(!told.iter().any(asked));
    assert!(loose.iter().all(asked));

    // And a call lands in the bound directory without being given one.
    let call = r#"{"jsonrpc":"2.0","id":2,"method":"tools/call","params":{"name":"project_entries","arguments":{}}}"#;
    let answer = send(door.url(), call, &[(http::PROJECT, &bound)]);
    assert!(answer.contains("no saved entries"), "{answer}");
}

/// The tools out of a `tools/list` answer, past the headers.
fn listed(response: &str) -> Vec<serde_json::Value> {
    let body = response.split("\r\n\r\n").nth(1).expect("a body");
    let answer: serde_json::Value = serde_json::from_str(body).expect("a frame");
    answer["result"]["tools"]
        .as_array()
        .expect("a list")
        .clone()
}

/// A project is whatever somebody called their directory, and a header value
/// is ASCII.
#[test]
fn a_project_survives_the_header_it_rides_on() {
    let awkward = std::path::Path::new("/Users/tianyi/文档/my project");
    let there_and_back = http::encoded(awkward);
    assert!(there_and_back.is_ascii(), "{there_and_back}");

    let scratch = Scratch::new("encoded");
    let runtime = tokio::runtime::Runtime::new().expect("a runtime");
    let server = Arc::new(Server::new().mount(&tools::project::TOOLS));
    let door = runtime
        .block_on(http::open_at(0, server))
        .expect("a free port");
    // The round trip is what the door does with it, so it is asked through the
    // door: a path it decoded wrongly is a directory that is not there.
    let call = r#"{"jsonrpc":"2.0","id":1,"method":"tools/call","params":{"name":"project_entries","arguments":{}}}"#;
    let answer = send(
        door.url(),
        call,
        &[(http::PROJECT, &http::encoded(scratch.path()))],
    );
    assert!(answer.contains("no saved entries"), "{answer}");
}

/// A request under the stateless revision, with the headers that repeat its
/// body: `name` is what `Mcp-Name` carries, for a call or a read.
fn current(url: &str, method: &str, params: serde_json::Value, name: Option<&str>) -> String {
    let mut params = params;
    params["_meta"] = serde_json::json!({
        "io.modelcontextprotocol/protocolVersion": "2026-07-28",
        "io.modelcontextprotocol/clientCapabilities": {},
    });
    let body = serde_json::json!({ "jsonrpc": "2.0", "id": 1, "method": method, "params": params });
    let mut headers = vec![
        ("MCP-Protocol-Version", "2026-07-28"),
        ("Mcp-Method", method),
    ];
    headers.extend(name.map(|name| ("Mcp-Name", name)));
    send(url, &body.to_string(), &headers)
}

fn body(response: &str) -> serde_json::Value {
    serde_json::from_str(response.split("\r\n\r\n").nth(1).expect("a body")).expect("a frame")
}

/// A client on the stateless revision is answered with no handshake, and every
/// result says it is complete, who answered, and how long it may be kept.
#[test]
fn the_stateless_revision_is_answered_without_a_handshake() {
    let (_scratch, _runtime, url) = door("current");
    let discover = current(&url, "server/discover", serde_json::json!({}), None);
    assert!(discover.starts_with("HTTP/1.1 200"), "{discover}");
    let discover = body(&discover)["result"].clone();
    assert_eq!(
        discover["supportedVersions"],
        serde_json::json!(["2026-07-28"])
    );
    assert!(discover["capabilities"]["tools"].is_object());
    assert!(discover["instructions"].is_string());

    let list = body(&current(&url, "tools/list", serde_json::json!({}), None))["result"].clone();
    for result in [&discover, &list] {
        assert_eq!(result["resultType"], "complete");
        assert_eq!(
            result["_meta"]["io.modelcontextprotocol/serverInfo"]["name"],
            "cydonia"
        );
        assert!(result["ttlMs"].as_u64().is_some());
        assert!(result["cacheScope"] == "private" || result["cacheScope"] == "public");
    }
    assert!(
        list["tools"]
            .as_array()
            .expect("tools")
            .iter()
            .any(|tool| tool["name"] == "board_list")
    );
}

/// A client that says `initialize` first keeps the revision it always had.
#[test]
fn an_initialize_is_answered_under_the_older_revision() {
    let (_scratch, _runtime, url) = door("legacy");
    let hello = r#"{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2025-06-18"}}"#;
    let answer = body(&send(&url, hello, &[]));
    assert_eq!(answer["result"]["protocolVersion"], "2025-06-18");
}

/// A revision this server does not speak is refused with the ones it does, so
/// the client can pick again.
#[test]
fn an_unsupported_revision_is_refused_with_the_supported_ones() {
    let (_scratch, _runtime, url) = door("unsupported");
    let frame = r#"{"jsonrpc":"2.0","id":1,"method":"tools/list","params":{"_meta":{"io.modelcontextprotocol/protocolVersion":"1900-01-01","io.modelcontextprotocol/clientCapabilities":{}}}}"#;
    let answer = send(
        &url,
        frame,
        &[
            ("MCP-Protocol-Version", "1900-01-01"),
            ("Mcp-Method", "tools/list"),
        ],
    );
    assert!(answer.starts_with("HTTP/1.1 400"), "{answer}");
    let error = body(&answer)["error"].clone();
    assert_eq!(error["code"], -32022);
    assert_eq!(
        error["data"]["supported"],
        serde_json::json!(["2026-07-28"])
    );
    assert_eq!(error["data"]["requested"], "1900-01-01");
}

/// The headers must say what the body says.
#[test]
fn a_header_that_disagrees_with_the_body_is_refused() {
    let (_scratch, _runtime, url) = door("mismatch");
    let call = serde_json::json!({ "name": "board_list", "arguments": {} });
    for name in [Some("article_list"), None] {
        let answer = current(&url, "tools/call", call.clone(), name);
        assert!(answer.starts_with("HTTP/1.1 400"), "{answer}");
        assert_eq!(body(&answer)["error"]["code"], -32020);
    }
}

/// A method this server does not serve is a 404 under the stateless revision.
#[test]
fn an_unknown_method_is_not_found() {
    let (_scratch, _runtime, url) = door("unknown");
    let answer = current(&url, "prompts/list", serde_json::json!({}), None);
    assert!(answer.starts_with("HTTP/1.1 404"), "{answer}");
    assert_eq!(body(&answer)["error"]["code"], -32601);
}

/// Each reference document is a skill of one file: listed with its frontmatter
/// and digest, got by its `SKILL.md` URI, and read through `resources/read`
/// with the bytes the digest covers.
#[test]
fn the_reference_documents_are_served_as_skills() {
    let (_scratch, _runtime, url) = door("skills");
    let discover = body(&current(
        &url,
        "server/discover",
        serde_json::json!({}),
        None,
    ));
    assert!(
        discover["result"]["capabilities"]["extensions"]["io.modelcontextprotocol/skills"]
            .is_object()
    );

    let list = body(&current(&url, "skills/list", serde_json::json!({}), None))["result"].clone();
    assert_eq!(list["resultType"], "complete");
    assert!(list["ttlMs"].as_u64().is_some());
    let skills = list["skills"].as_array().expect("skills");
    assert_eq!(skills.len(), prompts::resources::list().len());
    for skill in skills {
        let uri = skill["uri"].as_str().expect("a uri");
        let name = skill["frontmatter"]["name"].as_str().expect("a name");
        assert_eq!(uri, format!("skill://{name}/SKILL.md"));
        assert!(skill["frontmatter"]["description"].is_string());
        let file = &skill["resources"][0];
        assert_eq!(file["uri"], uri);

        let read = body(&current(
            &url,
            "resources/read",
            serde_json::json!({ "uri": uri }),
            Some(uri),
        ));
        let text = read["result"]["contents"][0]["text"]
            .as_str()
            .expect("its text");
        assert_eq!(file["size"], text.len());
        let digest: String = <sha2::Sha256 as sha2::Digest>::digest(text.as_bytes())
            .iter()
            .map(|byte| format!("{byte:02x}"))
            .collect();
        assert_eq!(file["digest"], format!("sha256:{digest}"));

        let got = body(&current(
            &url,
            "skills/get",
            serde_json::json!({ "uri": uri }),
            None,
        ));
        assert_eq!(got["result"]["skill"], *skill);
    }

    let missing = body(&current(
        &url,
        "skills/get",
        serde_json::json!({ "uri": "skill://nothing/SKILL.md" }),
        None,
    ));
    assert_eq!(missing["error"]["code"], -32602);
}

/// A session started before the documents were skills holds their old
/// addresses, and a read of one is still answered.
#[test]
fn a_reference_document_is_still_read_at_its_old_address() {
    let (_scratch, _runtime, url) = door("legacy-uri");
    let read = r#"{"jsonrpc":"2.0","id":1,"method":"resources/read","params":{"uri":"cydonia://resources/markdown"}}"#;
    let answer = body(&send(&url, read, &[]));
    assert!(
        answer["result"]["contents"][0]["text"]
            .as_str()
            .expect("its text")
            .contains("# Cydonia Markdown")
    );
}

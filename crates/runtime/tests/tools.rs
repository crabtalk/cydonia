use artifact::{
    kind::Kind,
    project::{Project as _, fs},
    session::{chat::ChatItem, number::Number, record::Record},
    testing::Scratch,
};
use cydonia_runtime::{
    Runtime,
    identity::{Shelf, Store as _},
};
use mcp::{Server, proto::Request, rail, testing::refused, tool::Outcome, tools};
use protocol::{
    agent::Identity, choices::Choices, project, projects::Handler as _, sessions::Handler as _,
};
use serde_json::json;
use std::{
    path::{Path, PathBuf},
    time::Duration,
};

#[test]
fn the_tools_see_the_runtimes_projects_and_a_window_call_with_no_window_is_refused() {
    let scratch = Scratch::new("tools");
    let dir = scratch.path().to_path_buf();
    let mut runtime = Runtime::load();
    runtime.serve_tools();
    assert!(!rail::is_open(&dir));
    runtime.open_project(dir.clone());
    assert!(rail::is_open(&dir));

    let response = Server::new()
        .mount(tools::browser::looking())
        .handle(
            &Request {
                id: Some(json!(1)),
                method: "tools/call".into(),
                params: Some(json!({"name": "browser_read"})),
            },
            Some(&dir),
        )
        .unwrap();
    let result = response.result.unwrap();
    assert_eq!(result["isError"], json!(true));

    runtime.close_project(dir.clone());
    assert!(!rail::is_open(&dir));
}

/// A scratch project with one session filed on disk, held open by a runtime
/// that answers the tools under a config directory of its own, whose
/// `settings.toml` is `settings`: the scratch, the runtime, the project, the
/// session the runtime holds for it, and its number.
fn filed(name: &str, settings: &str) -> (Scratch, Runtime, PathBuf, u64, u64) {
    let scratch = Scratch::new(name);
    let dir = scratch.path().to_path_buf();
    let config = dir.join("config");
    std::fs::create_dir_all(config.join("cydonia")).unwrap();
    std::fs::write(config.join("cydonia/settings.toml"), settings).unwrap();
    // Before the runtime starts a thread; nextest gives each test its own
    // process.
    unsafe { std::env::set_var("XDG_CONFIG_HOME", &config) };
    let project = dir.join("project");
    std::fs::create_dir_all(&project).unwrap();
    let store = fs::Project::new(&project);
    let id = store.create_session().unwrap();
    let record: Record = serde_json::from_value(json!({
        "id": id, "agent": "test", "title": "t", "name": null, "updated": 0, "items": []
    }))
    .unwrap();
    store.save_session(&record).unwrap();
    let number = artifact::entry::number(&project, Kind::Session, &id).unwrap();
    let mut runtime = Runtime::load();
    runtime.serve_tools();
    runtime.open_project(project.clone());
    let session = runtime.by_record(&record.id).expect("held on open");
    (scratch, runtime, project, session, number)
}

/// What `session_send` answers for session `number` of `project`, `runtime`
/// polled until it does.
fn send(runtime: &mut Runtime, project: &Path, number: u64) -> Outcome {
    session_send(
        runtime,
        project,
        json!({ "session": format!("#{number}"), "message": "hi" }),
    )
}

/// What `session_send` answers `args` with in `project`.
fn session_send(runtime: &mut Runtime, project: &Path, args: serde_json::Value) -> Outcome {
    call(runtime, project, "session_send", args)
}

/// What the session tool `tool` answers `args` with in `project`, `runtime`
/// polled until it does.
fn call(
    runtime: &mut Runtime,
    project: &Path,
    tool: &'static str,
    args: serde_json::Value,
) -> Outcome {
    let project = project.to_path_buf();
    let call = std::thread::spawn(move || {
        Server::new()
            .mount(&tools::session::TOOLS)
            .call(tool, args, Some(&project))
    });
    while !call.is_finished() {
        runtime.poll();
        std::thread::sleep(Duration::from_millis(10));
    }
    call.join().unwrap()
}

#[test]
fn a_send_to_a_session_the_runtime_does_not_hold_is_refused() {
    let (_scratch, mut runtime, project, session, number) = filed("unheld", "");
    runtime.remove(session);

    refused(send(&mut runtime, &project, number));

    let _ = std::fs::remove_dir_all(project.parent().unwrap());
}

#[test]
fn a_send_with_sessions_off_is_refused_and_nothing_is_queued() {
    let (_scratch, mut runtime, project, id, number) =
        filed("sessions-off", "[features]\nsessions = false\n");

    refused(send(&mut runtime, &project, number));

    let state = runtime.session(id).unwrap();
    assert!(state.queue.is_empty());
    assert!(
        !state
            .items
            .iter()
            .any(|item| matches!(item, ChatItem::User(_)))
    );
    let _ = std::fs::remove_dir_all(project.parent().unwrap());
}

#[test]
fn a_start_with_no_window_opens_a_session_in_the_runtime_and_announces_it() {
    let (_scratch, mut runtime, project, _, _) = filed(
        "start",
        "[[agents]]\nname = \"test\"\ncommand = \"/bin/false\"\n",
    );
    runtime.take();
    let started = session_send(
        &mut runtime,
        &project,
        json!({ "agent": "test", "message": "hi" }),
    );
    let Ok(started) = started else {
        panic!("the start was refused");
    };
    let id = started.data.unwrap()["id"].as_str().unwrap().to_owned();

    let session = runtime.by_record(&id).expect("held by the runtime");
    assert!(runtime.take().projects.iter().any(|event| matches!(
        event,
        project::Event::SessionHeld { session: started, .. } if *started == session
    )));
    let _ = std::fs::remove_dir_all(project.parent().unwrap());
}

#[test]
fn a_start_in_a_project_the_runtime_does_not_hold_is_refused() {
    let (_scratch, mut runtime, project, _, _) = filed(
        "start-unheld",
        "[[agents]]\nname = \"test\"\ncommand = \"/bin/false\"\n",
    );
    runtime.close_project(project.clone());
    refused(session_send(
        &mut runtime,
        &project,
        json!({ "agent": "test", "message": "hi" }),
    ));
    let _ = std::fs::remove_dir_all(project.parent().unwrap());
}

/// A scratch project held open by a runtime whose `settings.toml` lists the
/// agent `test`, with an agent identity on it working in the project and, where
/// `filed`, a session of that identity's filed on disk: the scratch, the
/// runtime, the project, the identity's id, and the session's record id.
fn identity_on(name: &str, filed: bool) -> (Scratch, Runtime, PathBuf, String, Option<String>) {
    let scratch = Scratch::new(name);
    let dir = scratch.path().to_path_buf();
    let config = dir.join("config");
    std::fs::create_dir_all(config.join("cydonia")).unwrap();
    std::fs::write(
        config.join("cydonia/settings.toml"),
        "[[agents]]\nname = \"test\"\ncommand = \"/bin/false\"\n",
    )
    .unwrap();
    // Before the runtime starts a thread; nextest gives each test its own
    // process.
    unsafe { std::env::set_var("XDG_CONFIG_HOME", &config) };
    let project = dir.join("project");
    std::fs::create_dir_all(&project).unwrap();
    let project = project.canonicalize().unwrap();
    let identity = Shelf::create(Identity::new(
        "Alice",
        project.clone(),
        "test",
        Choices::default(),
    ))
    .unwrap();
    let record = filed.then(|| {
        let store = fs::Project::new(&project);
        let id = store.create_session().unwrap();
        let record: Record = serde_json::from_value(json!({
            "id": id, "agent": "test", "title": "t", "name": null, "updated": 0,
            "items": [], "identity": identity.id,
        }))
        .unwrap();
        store.save_session(&record).unwrap();
        record.id
    });
    let mut runtime = Runtime::load();
    runtime.serve_tools();
    runtime.open_project(project.clone());
    runtime.take();
    (scratch, runtime, project, identity.id, record)
}

#[test]
fn a_send_to_an_agent_lands_in_its_current_session_queued() {
    let (_scratch, mut runtime, project, identity, record) = identity_on("current", true);
    let record = record.unwrap();

    let sent = session_send(
        &mut runtime,
        &project,
        json!({ "agent": identity, "message": "hi" }),
    );
    let Ok(sent) = sent else {
        panic!("the send was refused");
    };

    assert_eq!(sent.data.unwrap()["id"], json!(record));
    let session = runtime.by_record(&record).unwrap();
    let state = runtime.session(session).unwrap();
    assert!(state.queue.iter().any(|queued| queued.ends_with("hi")));
    assert!(
        !runtime
            .take()
            .projects
            .iter()
            .any(|event| matches!(event, project::Event::SessionHeld { .. }))
    );
    let _ = std::fs::remove_dir_all(project.parent().unwrap());
}

#[test]
fn a_send_to_an_agent_with_no_session_starts_one() {
    let (_scratch, mut runtime, project, identity, _) = identity_on("no-current", false);

    let started = session_send(
        &mut runtime,
        &project,
        json!({ "agent": identity, "message": "hi" }),
    );
    let Ok(started) = started else {
        panic!("the start was refused");
    };

    let id = started.data.unwrap()["id"].as_str().unwrap().to_owned();
    let session = runtime.by_record(&id).expect("held by the runtime");
    assert_eq!(
        runtime.session(session).unwrap().identity.as_deref(),
        Some(identity.as_str())
    );
    let _ = std::fs::remove_dir_all(project.parent().unwrap());
}

/// `@alice` is her latest session that is neither archived nor a terminal
/// run; with none, a send starts one and a read is refused.
#[test]
fn an_agents_address_is_its_current_session() {
    let (_scratch, runtime, project, identity, record) = identity_on("address", true);
    let store = fs::Project::new(&project);
    let filed = |mode: &str, updated: u64| {
        let record: Record = serde_json::from_value(json!({
            "id": store.create_session().unwrap(), "agent": "test", "title": "t",
            "name": null, "updated": updated, "items": [], "identity": identity,
            "mode": mode,
        }))
        .unwrap();
        store.save_session(&record).unwrap();
        record.id
    };
    let latest = filed("gui", 10);
    filed("terminal", 20);
    drop(runtime);
    let mut runtime = Runtime::load();
    runtime.serve_tools();
    runtime.open_project(project.clone());

    let hi = json!({ "session": "@alice", "message": "hi" });
    let Ok(sent) = session_send(&mut runtime, &project, hi.clone()) else {
        panic!("the send was refused");
    };
    assert_eq!(sent.data.unwrap()["id"], json!(latest));
    let read = json!({ "session": "@alice" });
    assert!(call(&mut runtime, &project, "session_read", read.clone()).is_ok());

    for id in [latest, record.unwrap()] {
        let session = runtime.by_record(&id).unwrap();
        runtime.close(session);
    }
    assert!(call(&mut runtime, &project, "session_read", read).is_err());
    let Ok(started) = session_send(&mut runtime, &project, hi) else {
        panic!("the start was refused");
    };
    let id = started.data.unwrap()["id"].as_str().unwrap().to_owned();
    let session = runtime.by_record(&id).unwrap();
    assert_eq!(
        runtime.session(session).unwrap().identity.as_deref(),
        Some(identity.as_str())
    );
    let nobody = json!({ "session": "@nobody", "message": "hi" });
    assert!(session_send(&mut runtime, &project, nobody).is_err());
}

/// What `session_send` answered starting a session on `agent` in `project`:
/// the session's reference.
fn started_on(runtime: &mut Runtime, project: &Path, agent: &str) -> String {
    let started = session_send(runtime, project, json!({ "agent": agent, "message": "hi" }));
    let Ok(started) = started else {
        panic!("the start was refused: {}", refused(started));
    };
    started.data.unwrap()["reference"]
        .as_str()
        .unwrap()
        .to_owned()
}

/// Renaming an agent's handle renumbers its sessions, held or filed in a shut
/// project, and the numbers they had still name them after another agent takes
/// the old handle.
#[test]
fn a_renamed_agents_sessions_answer_to_both_handles() {
    let (_scratch, mut runtime, project, identity, record) = identity_on("renamed", true);
    let record = record.unwrap();
    let held = runtime.by_record(&record).unwrap();
    let old = Number::agent("alice", 1);
    let new = Number::agent("ally", 1);
    assert_eq!(runtime.session(held).unwrap().number.as_ref(), Some(&old));

    let mut alice = Shelf::all()
        .into_iter()
        .find(|held| held.id == identity)
        .unwrap();
    assert!(Shelf::rename(&mut alice, "ally"));
    let mut shut = Runtime::load();
    shut.open_project(project.clone());
    let filed = shut.by_record(&record).unwrap();
    assert_eq!(shut.session(filed).unwrap().number.as_ref(), Some(&new));
    assert_eq!(shut.session(filed).unwrap().former, vec![old.clone()]);

    runtime.reload_agents();
    assert_eq!(runtime.session(held).unwrap().number.as_ref(), Some(&new));
    assert_eq!(runtime.session(held).unwrap().former, [old]);

    let next = Shelf::create(Identity::new(
        "Alice",
        project.clone(),
        "test",
        Choices::default(),
    ))
    .unwrap();
    runtime.reload_agents();
    assert_eq!(started_on(&mut runtime, &project, &next.id), "@alice#2");
    for session in ["@alice#1", "@ally#1"] {
        let read = Server::new().mount(&tools::session::TOOLS).call(
            "session_read",
            json!({ "session": session }),
            Some(&project),
        );
        assert!(read.is_ok(), "read as {session}");
    }
    let _ = std::fs::remove_dir_all(project.parent().unwrap());
}

/// An agent's sessions are numbered by its handle in the project: an agent
/// made again with a deleted one's handle goes on from its sessions there,
/// and starts from 1 in another project. A session is read by that name.
#[test]
fn an_agents_sessions_are_numbered_by_its_handle_in_the_project() {
    let (_scratch, mut runtime, project, identity, record) = identity_on("agent-numbers", true);
    let held = runtime.by_record(&record.unwrap()).unwrap();
    assert_eq!(
        runtime.session(held).unwrap().number,
        Some(Number::agent("alice", 1))
    );
    let read = Server::new().mount(&tools::session::TOOLS).call(
        "session_read",
        json!({ "session": "@alice#1" }),
        Some(&project),
    );
    assert!(read.is_ok(), "read by its agent's name");

    Shelf::remove("alice");
    let again = Shelf::create(Identity::new(
        "Alice",
        project.clone(),
        "test",
        Choices::default(),
    ))
    .unwrap();
    assert_ne!(again.id, identity);
    runtime.reload_agents();
    assert_eq!(started_on(&mut runtime, &project, &again.id), "@alice#2");

    let other = project.parent().unwrap().join("other");
    std::fs::create_dir_all(&other).unwrap();
    let other = other.canonicalize().unwrap();
    runtime.open_project(other.clone());
    Shelf::remove("alice");
    let elsewhere = Shelf::create(Identity::new(
        "Alice",
        other.clone(),
        "test",
        Choices::default(),
    ))
    .unwrap();
    runtime.reload_agents();
    assert_eq!(started_on(&mut runtime, &other, &elsewhere.id), "@alice#1");
    let _ = std::fs::remove_dir_all(project.parent().unwrap());
}

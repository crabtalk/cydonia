use artifact::{
    kind::Kind,
    project::{Project as _, fs},
    session::{chat::ChatItem, record::Record},
};
use cydonia_runtime::Runtime;
use mcp::{
    Server,
    proto::Request,
    rail,
    tool::{Outcome, Trouble},
    tools,
};
use protocol::{agent::Agent, project, projects::Handler as _, sessions::Handler as _};
use serde_json::json;
use std::{
    path::{Path, PathBuf},
    time::Duration,
};

#[test]
fn the_tools_see_the_runtimes_projects_and_a_window_call_with_no_window_is_refused() {
    let dir = std::env::temp_dir().join(format!("cydonia-tools-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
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
    let _ = std::fs::remove_dir_all(&dir);
}

/// A scratch project with one session filed on disk, held open by a runtime
/// that answers the tools under a config directory of its own, whose
/// `settings.toml` is `settings`.
fn filed(name: &str, settings: &str) -> (Runtime, PathBuf, Record, u64) {
    let dir = std::env::temp_dir().join(format!("cydonia-send-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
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
    (runtime, project, record, number)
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

/// What `session_send` answers `args` with in `project`, `runtime` polled
/// until it does.
fn session_send(runtime: &mut Runtime, project: &Path, args: serde_json::Value) -> Outcome {
    let project = project.to_path_buf();
    let call = std::thread::spawn(move || {
        Server::new()
            .mount(&tools::session::TOOLS)
            .call("session_send", args, Some(&project))
    });
    while !call.is_finished() {
        runtime.poll();
        std::thread::sleep(Duration::from_millis(10));
    }
    call.join().unwrap()
}

fn refused(outcome: Outcome) {
    match outcome {
        Err(Trouble::Refused(_)) => {}
        Err(Trouble::Invalid(why)) => panic!("invalid, not refused: {why}"),
        Ok(answer) => panic!("it worked: {}", answer.text),
    }
}

#[test]
fn a_send_to_a_session_the_runtime_does_not_hold_is_refused() {
    let (mut runtime, project, _, number) = filed("unheld", "");

    refused(send(&mut runtime, &project, number));

    let _ = std::fs::remove_dir_all(project.parent().unwrap());
}

#[test]
fn a_send_with_sessions_off_is_refused_and_nothing_is_queued() {
    let (mut runtime, project, record, number) =
        filed("sessions-off", "[features]\nsessions = false\n");
    let agent = Agent {
        name: "test".into(),
        id: None,
        command: "/bin/false".into(),
        args: Vec::new(),
        env: Default::default(),
    };
    let id = runtime.restore(project.clone(), agent, Ok(record), None);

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
    let (mut runtime, project, _, _) = filed(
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
        project::Event::SessionStarted { session: started, .. } if *started == session
    )));
    let _ = std::fs::remove_dir_all(project.parent().unwrap());
}

#[test]
fn a_start_in_a_project_the_runtime_does_not_hold_is_refused() {
    let (mut runtime, project, _, _) = filed(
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

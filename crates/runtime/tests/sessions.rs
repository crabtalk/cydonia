use artifact::{
    project::{Project as _, fs},
    session::{chat::ChatItem, mode::Mode, record::Record},
    testing::Scratch,
};
use cydonia_acp::proto::StopReason;
use cydonia_runtime::{
    Runtime,
    agent::acp,
    identity::{Shelf, Store as _},
    testing::agent,
    windows::Controller,
};
use futures::FutureExt as _;
use protocol::{
    agent::{Identity, Interactive},
    choices::Choices,
    session::{Connection, Event, Flight, Opening, Standing, State},
    sessions::Handler as _,
    team::Team,
    terminals,
};
use std::{
    path::{Path, PathBuf},
    sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    },
    time::{Duration, SystemTime, UNIX_EPOCH},
};

/// A session's state restored under `scratch`, for an agent that never runs.
fn state(scratch: &Scratch) -> State {
    State::restore(
        1,
        scratch.path().to_path_buf(),
        agent("/bin/false", &[]),
        record(),
        Choices::default(),
    )
}

fn record() -> Record {
    serde_json::from_value(serde_json::json!({
        "id": "test", "agent": "test", "title": "", "name": null,
        "updated": 1, "items": []
    }))
    .unwrap()
}

fn update(value: serde_json::Value) -> Event {
    Event::Update(Box::new(serde_json::from_value(value).unwrap()))
}

/// Poll `runtime` as it wakes until `done` holds, for up to five seconds.
async fn poll_until(runtime: &mut Runtime, done: impl Fn(&Runtime) -> bool) {
    let wake = runtime.waker();
    tokio::time::timeout(Duration::from_secs(5), async {
        while !done(runtime) {
            wake.notified().await;
            runtime.poll();
        }
    })
    .await
    .expect("the runtime never got there");
}

/// Whether the process with the pid written at `file` has gone.
fn gone(file: &Path) -> bool {
    let Ok(pid) = std::fs::read_to_string(file) else {
        return false;
    };
    !std::process::Command::new("kill")
        .args(["-0", pid.trim()])
        .status()
        .is_ok_and(|status| status.success())
}

async fn wait_until_gone(file: &Path) {
    tokio::time::timeout(Duration::from_secs(5), async {
        while !gone(file) {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await
    .expect("agent process survived closing the session");
}

/// Wait for the pid file an agent writes when it starts.
async fn started(file: &Path) {
    tokio::time::timeout(Duration::from_secs(5), async {
        while std::fs::read_to_string(file).is_ok_and(|pid| pid.trim().is_empty()) || !file.exists()
        {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await
    .expect("agent did not start");
}

#[test]
fn background_events_do_not_move_an_older_session_above_a_new_one() {
    let scratch = Scratch::new("session");
    let mut older = state(&scratch);
    let mut newer = state(&scratch);
    newer.updated = SystemTime::now();
    let before = older.touched();
    for event in [
        Event::Stderr("background diagnostic".into()),
        update(serde_json::json!({"sessionUpdate": "session_info_update", "title": "A title"})),
        update(
            serde_json::json!({"sessionUpdate": "available_commands_update", "availableCommands": []}),
        ),
        update(serde_json::json!({"sessionUpdate": "usage_update", "used": 1, "size": 100})),
        update(
            serde_json::json!({"sessionUpdate": "current_mode_update", "currentModeId": "code"}),
        ),
        update(serde_json::json!({"sessionUpdate": "config_option_update", "configOptions": []})),
        Event::Lost,
    ] {
        older.apply(&event);
        assert_eq!(older.touched(), before);
        assert!(newer.touched() > older.touched());
    }
    assert_eq!(older.title, "A title");
    assert_eq!(older.usage.unwrap().used, 1);
}

#[test]
fn agent_events_preserve_user_submission_order() {
    let scratch = Scratch::new("session");
    let mut state = state(&scratch);
    for event in [
        update(
            serde_json::json!({"sessionUpdate": "agent_message_chunk", "content": {"type": "text", "text": "hello"}}),
        ),
        update(
            serde_json::json!({"sessionUpdate": "agent_thought_chunk", "content": {"type": "text", "text": "thinking"}}),
        ),
        update(
            serde_json::json!({"sessionUpdate": "tool_call", "toolCallId": "tool", "title": "Read"}),
        ),
        update(
            serde_json::json!({"sessionUpdate": "tool_call_update", "toolCallId": "tool", "status": "completed"}),
        ),
        update(serde_json::json!({"sessionUpdate": "plan", "entries": []})),
        Event::TurnEnded(Ok(StopReason::EndTurn)),
    ] {
        state.updated = UNIX_EPOCH;
        state.apply(&event);
        assert_eq!(state.touched(), 0);
    }
}

#[test]
fn queued_submission_updates_order_immediately_and_survives_restore() {
    let scratch = Scratch::new("session");
    let mut runtime = Runtime::load();
    let mut held = record();
    held.items.push(ChatItem::User("previous prompt".into()));
    let id = runtime.restore(
        scratch.path().to_path_buf(),
        agent("/bin/false", &[]),
        Ok(held),
        None,
    );
    runtime.send(id, "next prompt".into());
    let state = runtime.session(id).unwrap();
    assert!(state.touched() > 1000);
    assert_eq!(state.queue.front().map(String::as_str), Some("next prompt"));
    let mut ended = state.clone();
    ended.apply(&Event::TurnEnded(Ok(StopReason::EndTurn)));
    assert_eq!(ended.updated, state.updated);
    let touched = state.touched();
    runtime.settle_writes();
    let stored = fs::Project::new(scratch.path()).sessions().pop().unwrap();
    let restored = runtime.restore(
        scratch.path().to_path_buf(),
        agent("/bin/false", &[]),
        Err(stored),
        None,
    );
    assert_eq!(
        runtime.session(restored).unwrap().touched() / 1000,
        touched / 1000
    );
}

#[test]
fn archived_sessions_ignore_events_and_queued_prompts() {
    let scratch = Scratch::new("session");
    let mut runtime = Runtime::load();
    let id = runtime.restore(
        scratch.path().to_path_buf(),
        agent("/bin/false", &[]),
        Ok(record()),
        None,
    );
    runtime.send(id, "queued".into());
    runtime.close(id);
    let before = runtime.session(id).unwrap().touched();
    runtime.send(id, "late prompt".into());
    let state = runtime.session(id).unwrap();
    assert!(state.closed);
    assert_eq!(state.connection, Connection::Idle);
    assert!(state.queue.is_empty());
    assert!(state.items.is_empty());
    assert_eq!(state.touched(), before);
}

#[test]
fn cancelling_startup_terminates_an_agent_stuck_in_initialize() {
    let scratch = Scratch::new("session");
    let pid = scratch.path().join("pid");
    let script = format!("echo $$ > '{}'; exec sleep 60", pid.display());
    let mut runtime = Runtime::load();
    let entry = agent("/bin/sh", &["-c", &script]);
    let id = runtime.restore(scratch.path().to_path_buf(), entry, Ok(record()), None);
    runtime.resume(id);
    acp::runtime().block_on(async {
        started(&pid).await;
        runtime.close(id);
        wait_until_gone(&pid).await;
    });
}

#[test]
fn archiving_a_connected_session_terminates_its_agent() {
    const AGENT: &str = r#"
import json, os, sys
open(sys.argv[1], 'w').write(str(os.getpid()))
for line in sys.stdin:
    req = json.loads(line)
    if 'id' not in req:
        continue
    if req['method'] == 'initialize':
        result = {'protocolVersion': 1, 'agentCapabilities': {}, 'authMethods': []}
    elif req['method'] == 'session/new':
        result = {'sessionId': 'test'}
    elif req['method'] == 'session/prompt':
        result = {'stopReason': 'end_turn'}
    else:
        result = {}
    print(json.dumps({'jsonrpc': '2.0', 'id': req['id'], 'result': result}), flush=True)
"#;
    let scratch = Scratch::new("session");
    let pid = scratch.path().join("pid");
    let pid_arg = pid.display().to_string();
    let mut runtime = Runtime::load();
    let entry = agent("/usr/bin/python3", &["-u", "-c", AGENT, &pid_arg]);
    let id = runtime.restore(scratch.path().to_path_buf(), entry, Ok(record()), None);
    runtime.resume(id);
    acp::runtime().block_on(async {
        poll_until(&mut runtime, |runtime| runtime.session(id).unwrap().live()).await;
        runtime.send(id, "first prompt".into());
        assert!(runtime.session(id).unwrap().touched() > 1000);
        runtime.send(id, "queued prompt".into());
        let submitted = runtime.session(id).unwrap().updated;
        poll_until(&mut runtime, |runtime| {
            let state = runtime.session(id).unwrap();
            state.queue.is_empty() && !state.streaming
        })
        .await;
        let state = runtime.session(id).unwrap();
        assert_eq!(
            state.updated, submitted,
            "dispatch must not reorder sessions"
        );
        runtime.close(id);
        let state = runtime.session(id).unwrap();
        assert!(state.closed);
        assert!(!state.live());
        wait_until_gone(&pid).await;
    });
}

#[test]
fn archived_history_unloads_and_metadata_edits_preserve_the_disk_transcript() {
    let scratch = Scratch::new("session");
    let mut held = record();
    held.items.push(ChatItem::User("Keep this message".into()));
    held.items.push(ChatItem::Agent("And this response".into()));
    held.draft = "unfinished draft".into();
    held.closed = true;
    let store = fs::Project::new(scratch.path());
    store.save_session(&held).unwrap();
    let mut runtime = Runtime::load();
    let id = runtime.restore(
        scratch.path().to_path_buf(),
        agent("/bin/false", &[]),
        Ok(held),
        None,
    );
    runtime.unload_history(id, false);
    let state = runtime.session(id).unwrap();
    assert!(state.history_unloaded);
    assert!(state.items.is_empty());
    assert!(state.draft.is_empty());
    assert!(!state.unsaid());
    runtime.rename(id, Some("Renamed archive".into()));
    runtime.settle_writes();
    runtime.unload_history(id, false);
    let saved = store.session("test").unwrap();
    assert_eq!(saved.items.len(), 2);
    assert_eq!(saved.draft, "unfinished draft");
    assert_eq!(saved.name.as_deref(), Some("Renamed archive"));
    assert!(runtime.load_history(id));
    let state = runtime.session(id).unwrap();
    assert!(state.items.len() >= 2);
    assert_eq!(state.draft, "unfinished draft");
}

#[test]
fn missing_archive_cannot_be_overwritten_with_an_empty_transcript() {
    let scratch = Scratch::new("session");
    let mut held = record();
    held.items.push(ChatItem::User("Persisted message".into()));
    held.closed = true;
    let store = fs::Project::new(scratch.path());
    store.save_session(&held).unwrap();
    let mut runtime = Runtime::load();
    let id = runtime.restore(
        scratch.path().to_path_buf(),
        agent("/bin/false", &[]),
        Ok(held),
        None,
    );
    runtime.unload_history(id, false);
    store.remove_session("test").unwrap();
    assert!(!runtime.load_history(id));
    runtime.flush(id);
    runtime.settle_writes();
    assert!(store.sessions().is_empty());
}

/// A session given its number before anything is said in it is on disk under
/// that number, where the tools look for it — one opened holds its record id
/// from the start, with no file under it.
#[test]
fn minting_a_record_writes_the_session() {
    let scratch = Scratch::new("session");
    let mut runtime = Runtime::load();
    let id = runtime.open(Opening {
        entry: agent("/bin/false", &[]),
        cwd: scratch.path().to_path_buf(),
        mode: Mode::Gui,
        preferences: Some(Choices::default()),
        seed: None,
        identity: None,
    });
    let state = runtime.session(id).unwrap();
    assert!(state.unsaid());
    assert!(state.filed().is_none());
    let record = runtime.mint_record(id).unwrap();
    assert!(runtime.session(id).unwrap().filed().is_some());
    let store = fs::Project::new(scratch.path());
    assert!(store.session(&record).is_some());
    let catalog = artifact::entry::catalog(&store).unwrap();
    assert!(
        catalog.iter().any(|entry| entry.id == record),
        "the tools list it"
    );
}

#[test]
fn terminal_runs_are_filed_and_held_again_as_terminal_sessions() {
    let scratch = Scratch::new("session");
    let mut runtime = Runtime::load();
    let id = runtime.open(Opening {
        entry: agent("", &[]),
        cwd: scratch.path().to_path_buf(),
        mode: Mode::Terminal,
        preferences: Some(Choices::default()),
        seed: None,
        identity: None,
    });
    runtime.terminal_title(id, "✳ Fix the parser".into());
    runtime.terminal_title(id, String::new());
    let state = runtime.session(id).unwrap();
    assert_eq!(state.title, "Fix the parser");
    let record = state.filed().expect("filed when it opens").to_owned();
    assert!(state.number.is_some());
    assert_eq!(state.navigation_key().as_deref(), Some(record.as_str()));
    runtime.settle_writes();
    let stored = fs::Project::new(scratch.path()).session(&record).unwrap();
    assert_eq!(stored.mode, Mode::Terminal);
    assert!(stored.items.is_empty());
    assert_eq!(stored.title, "Fix the parser");

    let held = runtime.restore(
        scratch.path().to_path_buf(),
        agent("", &[]),
        Ok(stored),
        None,
    );
    let held = runtime.session(held).unwrap();
    assert_eq!(held.mode, Mode::Terminal);
    assert_eq!(held.record.as_deref(), Some(record.as_str()));
    assert_eq!(held.title, "Fix the parser");
}

#[test]
fn a_restored_session_takes_its_identitys_choices_only_when_given_them() {
    let scratch = Scratch::new("session");
    let mut runtime = Runtime::load();
    let picked = Choices {
        mode: Some("plan".into()),
        ..Choices::default()
    };
    let restore = |runtime: &mut Runtime, choices: Option<Choices>| {
        runtime.restore(
            scratch.path().to_path_buf(),
            agent("/bin/false", &[]),
            Ok(record()),
            Some(("alice".into(), choices)),
        )
    };
    let taken = restore(&mut runtime, Some(picked.clone()));
    let kept = restore(&mut runtime, None);
    let taken = runtime.session(taken).unwrap();
    assert_eq!(taken.identity.as_deref(), Some("alice"));
    assert_eq!(taken.preferences, picked);
    let kept = runtime.session(kept).unwrap();
    assert_eq!(kept.identity.as_deref(), Some("alice"));
    assert_eq!(kept.preferences, Choices::default());
}

/// A runtime with one terminal run, asked of the window behind the controller,
/// which answers `answer`; the count is of the runs the window was asked for.
fn terminal_run(
    scratch: &Scratch,
    answer: Result<(), String>,
) -> (Runtime, u64, Controller, Arc<AtomicUsize>) {
    let identity = Shelf::create(Identity {
        terminal: Some(Interactive {
            command: "agent".into(),
            args: Vec::new(),
            env: Default::default(),
        }),
        ..Identity::new(
            "Alice",
            scratch.path().to_path_buf(),
            "test",
            Choices::default(),
        )
    })
    .unwrap();
    let mut runtime = Runtime::load();
    let window = runtime.windows.attach();
    let asked = Arc::new(AtomicUsize::new(0));
    let count = asked.clone();
    runtime
        .windows
        .serve::<terminals::Service>(window, move |_| {
            count.fetch_add(1, Ordering::SeqCst);
            std::future::ready(answer.clone().map(terminals::Response::start)).boxed()
        });
    let id = runtime.open(Opening {
        entry: agent("agent", &[]),
        cwd: scratch.path().to_path_buf(),
        mode: Mode::Terminal,
        preferences: Some(Choices::default()),
        seed: None,
        identity: Some(identity.id),
    });
    (runtime, id, window, asked)
}

#[test]
fn a_terminal_run_is_kept_however_its_process_ends() {
    let scratch = Scratch::config_home("terminal-ends");
    let (mut runtime, id, _, asked) = terminal_run(&scratch, Ok(()));
    let record = runtime.session(id).unwrap().record.clone().unwrap();
    let store = fs::Project::new(scratch.path());

    runtime.terminal(id, Standing::Running);
    assert!(runtime.session(id).unwrap().live());
    runtime.resume(id);
    assert_eq!(asked.load(Ordering::SeqCst), 1, "it is already running");

    runtime.terminal(id, Standing::Failed);
    let state = runtime.session(id).unwrap();
    assert_eq!(state.connection, Connection::Lost);
    assert!(!state.closed);
    runtime.settle_writes();
    assert!(!store.session(&record).unwrap().closed);

    runtime.resume(id);
    assert_eq!(asked.load(Ordering::SeqCst), 2);
    runtime.terminal(id, Standing::Running);
    runtime.terminal(id, Standing::Exited);
    assert!(runtime.session(id).unwrap().closed);
    runtime.settle_writes();
    assert!(store.session(&record).unwrap().closed);

    runtime.unarchive(id);
    runtime.resume(id);
    assert_eq!(asked.load(Ordering::SeqCst), 3);
}

#[test]
fn a_terminal_run_can_start_again_once_its_window_is_gone() {
    let scratch = Scratch::config_home("terminal-window");
    let (mut runtime, id, window, _) = terminal_run(&scratch, Ok(()));
    runtime.terminal(id, Standing::Running);
    runtime.windows.detach(window);
    runtime.poll();
    let state = runtime.session(id).unwrap();
    assert!(state.idle());
    assert!(!state.closed);
}

#[tokio::test]
async fn a_terminal_run_its_window_never_answered_for_is_unreachable() {
    let scratch = Scratch::config_home("terminal-refused");
    let (mut runtime, id, _, _) = terminal_run(&scratch, Err("gone".into()));
    poll_until(&mut runtime, |runtime| {
        runtime.session(id).unwrap().connection == Connection::Lost
    })
    .await;
    assert!(!runtime.session(id).unwrap().closed);
}

#[test]
fn a_prompt_tells_an_agent_the_team_it_is_in() {
    use protocol::agents::Handler as _;
    const AGENT: &str = r#"
import json, sys
for line in sys.stdin:
    req = json.loads(line)
    if 'id' not in req:
        continue
    if req['method'] == 'initialize':
        result = {'protocolVersion': 1, 'agentCapabilities': {}, 'authMethods': []}
    elif req['method'] == 'session/new':
        result = {'sessionId': 'test'}
    elif req['method'] == 'session/prompt':
        open(sys.argv[1], 'w').write(json.dumps(req['params']['prompt']))
        result = {'stopReason': 'end_turn'}
    else:
        result = {}
    print(json.dumps({'jsonrpc': '2.0', 'id': req['id'], 'result': result}), flush=True)
"#;
    let scratch = Scratch::config_home("session-team");
    let cwd = scratch.path().to_path_buf();
    let told = cwd.join("told");
    let mut runtime = Runtime::load();
    let [alice, bob] = ["Alice", "Bob"].map(|name| {
        let identity = Identity::new(name, cwd.clone(), "test", Choices::default());
        runtime.create(identity).unwrap()
    });
    let team = runtime.create_team(Team::new("Reviewers")).unwrap();
    for identity in [&alice, &bob] {
        assert!(runtime.place(identity.id.clone(), Some(team.id.clone()), usize::MAX));
    }
    let entry = agent(
        "/usr/bin/python3",
        &["-u", "-c", AGENT, &told.display().to_string()],
    );
    let id = runtime.restore(cwd, entry, Ok(record()), Some((alice.id, None)));
    runtime.resume(id);
    acp::runtime().block_on(async {
        poll_until(&mut runtime, |runtime| runtime.session(id).unwrap().live()).await;
        runtime.send(id, "hello".into());
        poll_until(&mut runtime, |runtime| {
            !runtime.session(id).unwrap().streaming
        })
        .await;
    });
    let told = std::fs::read_to_string(told).unwrap();
    assert!(told.contains("Reviewers"));
    assert!(told.contains("@bob"));
}

/// What a save writes is the items from `changed_from` on, over those the
/// last save left.
#[test]
fn every_item_a_change_touches_is_in_the_next_save() {
    let update =
        |value: serde_json::Value| Event::Update(Box::new(serde_json::from_value(value).unwrap()));
    let said = |kind: &str, text: &str| {
        update(serde_json::json!({
            "sessionUpdate": kind, "content": { "type": "text", "text": text }
        }))
    };
    let tool = |id: &str| {
        update(serde_json::json!({
            "sessionUpdate": "tool_call", "toolCallId": id, "title": id, "status": "in_progress"
        }))
    };
    let done = |id: &str| {
        update(serde_json::json!({
            "sessionUpdate": "tool_call_update", "toolCallId": id, "status": "completed"
        }))
    };
    let prompted = |text: &str| Event::Prompted {
        content: text.into(),
        at: 1,
        flight: Flight {
            at: SystemTime::now(),
            used: 0,
        },
    };
    let events = [
        prompted("one"),
        said("agent_thought_chunk", "hm"),
        said("agent_message_chunk", "a"),
        said("agent_message_chunk", "b"),
        tool("first"),
        tool("second"),
        said("agent_message_chunk", "c"),
        done("first"),
        Event::Stderr("x".into()),
        Event::Stderr("y".into()),
        said("agent_message_chunk", "d"),
        Event::Lost,
        prompted("two"),
        said("agent_message_chunk", "e"),
        Event::Rewound(4),
        prompted("three"),
        Event::TurnEnded(Ok(StopReason::Cancelled)),
    ];
    for every in 1..=3 {
        let mut state = State::new(
            1,
            agent("/bin/false", &[]),
            PathBuf::from("/"),
            Mode::Gui,
            Choices::default(),
        );
        let mut saved: Vec<ChatItem> = Vec::new();
        for (ix, event) in events.iter().enumerate() {
            state.apply(event);
            if ix % every == 0 || ix + 1 == events.len() {
                let from = state.changed_from;
                saved.truncate(from);
                saved.extend(state.to_record_from(from).items);
                state.changed_from = state.items.len();
                assert_eq!(
                    serde_json::to_value(&saved).unwrap(),
                    serde_json::to_value(&state.items).unwrap(),
                    "after event {ix}, saving every {every}",
                );
            }
        }
    }
}

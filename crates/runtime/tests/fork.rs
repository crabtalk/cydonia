use artifact::{
    project::Project as _,
    session::chat::{AppData, ChatItem},
    testing::Scratch,
};
use cydonia_runtime::{
    Runtime,
    agent::acp::{self, Event, Launch, Session},
    testing::agent,
};
use protocol::{app, apps, sessions::Handler as _};
use std::time::Duration;

const AGENT: &str = r#"
import json, sys
for line in sys.stdin:
    req = json.loads(line)
    method = req.get('method')
    if 'id' not in req:
        continue
    if method == 'initialize':
        result = {'protocolVersion': 1, 'agentCapabilities': {'loadSession': True}, 'authMethods': []}
    elif method == 'session/new':
        result = {'sessionId': 'fork'}
    elif method == 'session/load':
        if req['params']['sessionId'] == 'gone':
            print(json.dumps({'jsonrpc': '2.0', 'id': req['id'], 'error': {'code': -32002, 'message': 'missing'}}), flush=True)
            continue
        result = {}
    elif method == 'session/prompt':
        assert req['params']['sessionId'] == 'fork'
        print(json.dumps({'jsonrpc': '2.0', 'method': 'session/update', 'params': {
            'sessionId': 'fork', 'update': {'sessionUpdate': 'agent_message_chunk', 'content': {
                'type': 'text', 'text': json.dumps(req['params']['prompt'])}}}}), flush=True)
        result = {'stopReason': 'end_turn'}
    else:
        print(json.dumps({'jsonrpc': '2.0', 'id': req['id'], 'error': {'code': -32601, 'message': 'unsupported'}}), flush=True)
        continue
    print(json.dumps({'jsonrpc': '2.0', 'id': req['id'], 'result': result}), flush=True)
"#;

async fn answer(events: &mut acp::Events) -> String {
    tokio::time::timeout(Duration::from_secs(10), async {
        let mut text = String::new();
        loop {
            match events.recv().await.expect("agent closed") {
                Event::Update(cydonia_acp::proto::SessionUpdate::AgentMessageChunk(chunk)) => {
                    if let cydonia_acp::proto::ContentBlock::Text(body) = chunk.content {
                        text.push_str(&body.text);
                    }
                }
                Event::TurnDone(result) => {
                    result.unwrap();
                    return text;
                }
                _ => {}
            }
        }
    })
    .await
    .expect("prompt timed out")
}

#[test]
fn fork_context_is_sent_once_and_completed_forks_resume_without_reimporting() {
    acp::runtime().block_on(async {
        let history = acp::history(&[
            ChatItem::User("unique prior question".into()),
            ChatItem::Agent("unique prior answer".into()),
        ]);
        let (tx, mut events) = acp::channel();
        let session = Session::spawn(
            &agent("/usr/bin/python3", &["-u", "-c", AGENT]),
            Launch {
                history: Some(history.clone()),
                history_pending: true,
                ..Launch::new(std::env::temp_dir())
            },
            tx,
        )
        .await
        .unwrap();
        assert!(!session.loaded);
        assert!(
            events.try_recv().is_err(),
            "opening a fork must not run a turn"
        );
        session.prompt("edited question", None, None, None, None);
        let text = answer(&mut events).await;
        assert!(text.contains("unique prior question"));
        assert!(text.contains("unique prior answer"));
        assert!(text.contains("edited question"));
        session.prompt("next question", None, None, None, None);
        let text = answer(&mut events).await;
        assert!(!text.contains("unique prior question"));
        drop(session);

        let (tx, mut events) = acp::channel();
        let loaded = Session::spawn(
            &agent("/usr/bin/python3", &["-u", "-c", AGENT]),
            Launch {
                previous: Some("fork".into()),
                history: Some(history),
                history_pending: false,
                ..Launch::new(std::env::temp_dir())
            },
            tx,
        )
        .await
        .unwrap();
        assert!(loaded.loaded);
        loaded.prompt("after reopening", None, None, None, None);
        assert!(!answer(&mut events).await.contains("unique prior question"));
    });
}

#[test]
fn tool_history_is_context_in_order() {
    let items = vec![
        ChatItem::User("question".into()),
        ChatItem::Process {
            command: "echo example".into(),
            output: "example".into(),
        },
        ChatItem::Agent("answer".into()),
    ];
    let history = acp::history(&items);
    assert_eq!(history.len(), items.len());
    assert_eq!(history[1].role, cydonia_acp::client::HistoryRole::Tool);
    assert_eq!(
        history[1].content,
        vec![cydonia_acp::proto::ContentBlock::from(
            "echo example\nexample"
        )]
    );
}

#[test]
fn unsent_fork_reimports_after_loading_and_missing_agent_state_uses_saved_history() {
    acp::runtime().block_on(async {
        for (previous, pending, loaded) in [("fork", true, true), ("gone", false, false)] {
            let (tx, mut events) = acp::channel();
            let session = Session::spawn(
                &agent("/usr/bin/python3", &["-u", "-c", AGENT]),
                Launch {
                    previous: Some(previous.into()),
                    history: Some(acp::history(&[ChatItem::Agent("preserved context".into())])),
                    history_pending: pending,
                    ..Launch::new(std::env::temp_dir())
                },
                tx,
            )
            .await
            .unwrap();
            assert_eq!(session.loaded, loaded);
            session.prompt("continue", None, None, None, None);
            assert!(answer(&mut events).await.contains("preserved context"));
        }
    });
}

#[test]
fn an_empty_fork_is_saved_with_its_draft_before_any_prompt() {
    use artifact::{
        project::{Project as _, fs::Project},
        session::record::Record,
    };
    let scratch = Scratch::new("fork");
    let path = scratch.path().to_path_buf();
    let record: Record = serde_json::from_value(serde_json::json!({
        "id": "source", "agent": "fake", "title": "Original", "name": null,
        "updated": 1, "items": [{"User": "editable prompt"}]
    }))
    .unwrap();
    let mut runtime = Runtime::load();
    let source = runtime.restore(
        path.clone(),
        agent("/usr/bin/python3", &["-u", "-c", AGENT]),
        Ok(record),
        None,
    );
    runtime.fork(source, 0).unwrap();
    let records = Project::new(&path).sessions();
    assert_eq!(records.len(), 1);
    let saved = records.into_iter().next().unwrap();
    assert_ne!(saved.id, "source");
    let saved = Project::new(&path).session(&saved.id).unwrap();
    let restored = runtime.restore(
        path.clone(),
        agent("/usr/bin/python3", &["-u", "-c", AGENT]),
        Ok(saved),
        None,
    );
    let restored = runtime.session(restored).unwrap();
    assert!(restored.items.is_empty());
    assert_eq!(restored.draft, "editable prompt");
    assert!(restored.fork.is_some());
    assert_eq!(restored.replay, Some(0));
}

#[test]
fn a_fork_keeps_what_its_apps_show_once_the_original_is_deleted() {
    let _home = Scratch::config_home("fork-apps");
    let scratch = Scratch::new("fork-apps");
    let store = scratch.store();
    let data = AppData {
        input: "{}".into(),
        result: r#"{"content":[]}"#.into(),
    };
    let record = store.create_session().unwrap();
    store.save_app_data(&record, "1", &data).unwrap();
    let stored = serde_json::from_value(serde_json::json!({
        "id": record, "agent": "test", "title": "", "name": null, "updated": 1,
        "items": [
            {"User": "list them"},
            {"App": {"id": "1", "server": "up", "tool": "list", "title": "List", "page": "ui://up/list"}},
            {"User": "again"},
        ],
    }))
    .unwrap();
    store.save_session(&stored).unwrap();
    let mut runtime = Runtime::load();
    let entry =
        serde_json::from_value(serde_json::json!({ "id": "test", "name": "", "command": "false" }));
    let original = runtime.restore(
        scratch.path().to_path_buf(),
        entry.unwrap(),
        Ok(stored),
        None,
    );
    let fork = runtime.fork(original, 2).unwrap();
    runtime.delete(original);
    runtime.settle_writes();
    assert!(store.app_data(&record, "1").is_err());

    apps::Handler::data(&mut runtime, fork, "1".into(), 1);
    runtime.settle_writes();
    runtime.poll();
    assert_eq!(
        runtime.take().apps,
        [app::Event::Data {
            ticket: 1,
            data: Ok(data)
        }]
    );
}

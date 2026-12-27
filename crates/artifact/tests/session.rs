use cydonia_artifact::{
    project::Project as _,
    session::{chat::ChatItem, mode::Mode, record::Record},
};

use cydonia_artifact::testing::Scratch;

#[test]
fn message_times_survive_round_trip_and_legacy_records_stay_readable() {
    let legacy = serde_json::json!({
        "agent": "claude",
        "title": "Hello",
        "name": null,
        "updated": 1757000000_u64,
        "items": [{"User": "Hello"}]
    });
    let mut record: Record = serde_json::from_value(legacy).unwrap();
    assert!(record.sent_at.is_empty());
    record.sent_at.insert(0, 1756999900);

    let restored: Record = serde_json::from_str(&serde_json::to_string(&record).unwrap()).unwrap();
    assert_eq!(restored.sent_at.get(&0), Some(&1756999900));
    assert!(matches!(&restored.items[0], ChatItem::User(text) if text == "Hello"));
}

#[test]
fn a_session_filed_with_what_its_apps_answered_still_holds_it() {
    let call = serde_json::json!({"App": {
        "id": "1", "server": "up", "tool": "list", "title": "List", "page": "ui://up/list",
        "input": "{}", "result": "{\"content\":[]}"
    }});
    let item: ChatItem = serde_json::from_value(call.clone()).unwrap();
    let ChatItem::App(app) = &item else {
        panic!("not an app's call");
    };
    assert_eq!(app.data.as_ref().unwrap().result, "{\"content\":[]}");
    assert_eq!(serde_json::to_value(&item).unwrap(), call);
}

fn source() -> Record {
    serde_json::from_value(serde_json::json!({
        "id": "original", "agent": "claude", "session": "agent-original",
        "title": "Project", "name": null, "updated": 1, "closed": true,
        "items": [{"User": "first"}, {"Agent": "answer"}, {"User": "edit me"}, {"Agent": "excluded"}],
        "sent_at": {"0": 10, "2": 20}
    })).unwrap()
}

#[test]
fn fork_retains_only_prior_history_and_does_not_reuse_agent_identity() {
    let original = source();
    let before = serde_json::to_value(&original).unwrap();
    let fork = original.fork_at(2).unwrap();
    assert_eq!(fork.items.len(), 2);
    assert_eq!(fork.draft, "edit me");
    assert_eq!(fork.session, None);
    assert_eq!(fork.id, "");
    assert_eq!(fork.number, None);
    assert!(!fork.closed);
    assert_eq!(fork.sent_at.keys().copied().collect::<Vec<_>>(), vec![0]);
    assert_eq!(serde_json::to_value(&original).unwrap(), before);
    let restored: Record = serde_json::from_str(&serde_json::to_string(&fork).unwrap()).unwrap();
    assert_eq!(restored.replay, Some(2));
    let origin = restored.fork.unwrap();
    assert_eq!(origin.session, "original");
}

#[test]
fn a_draft_is_read_back_with_its_session() {
    let scratch = Scratch::new("session-draft");
    let store = scratch.store();
    let mut fork = source().fork_at(2).unwrap();
    fork.id = store.create_session().unwrap();
    store.save_session(&fork).unwrap();
    assert_eq!(store.session(&fork.id).unwrap().draft, "edit me");

    store.save_draft(&fork.id, "edited again").unwrap();
    assert_eq!(store.session(&fork.id).unwrap().draft, "edited again");
    assert_eq!(store.session(&fork.id).unwrap().items.len(), 2);

    store.save_draft(&fork.id, "").unwrap();
    assert_eq!(store.session(&fork.id).unwrap().draft, "");
}

#[test]
fn a_draft_in_a_record_written_before_drafts_moved_is_read() {
    let scratch = Scratch::new("session-old-draft");
    let dir = scratch.store().init().unwrap().join("sessions");
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(
        dir.join("1757000000000.json"),
        r#"{"agent":"claude","title":"","name":null,"updated":1,"items":[],"draft":"half typed"}"#,
    )
    .unwrap();
    let store = scratch.store();
    assert_eq!(store.session("1757000000000").unwrap().draft, "half typed");

    store.save_draft("1757000000000", "").unwrap();
    assert_eq!(store.session("1757000000000").unwrap().draft, "");
}

#[test]
fn first_message_can_fork_and_non_user_positions_are_rejected() {
    let original = source();
    let fork = original.fork_at(0).unwrap();
    assert!(fork.items.is_empty());
    assert!(fork.sent_at.is_empty());
    assert_eq!(fork.draft, "first");
    assert!(original.fork_at(1).is_none());
    assert!(original.fork_at(4).is_none());
    assert!(original.fork_at(usize::MAX).is_none());
}

#[test]
fn replay_is_read_from_where_an_older_fork_kept_it() {
    let pending: Record = serde_json::from_value(serde_json::json!({
        "agent": "fake", "title": "", "name": null, "updated": 1, "items": [],
        "fork": {"session": "original", "title": "Original", "before": 2, "pending": true}
    }))
    .unwrap();
    assert_eq!(pending.replay, Some(2));
    let written = serde_json::to_value(&pending).unwrap();
    assert!(written["fork"].get("pending").is_none());
    let done: Record = serde_json::from_value(serde_json::json!({
        "agent": "fake", "title": "", "name": null, "updated": 1, "items": [],
        "fork": {"session": "original", "title": "Original", "before": 2, "pending": false}
    }))
    .unwrap();
    assert_eq!(done.replay, None);
}

#[test]
fn session_launch_mode_defaults_to_gui_and_terminal_mode_roundtrips() {
    let mut record = source();
    assert_eq!(record.mode, Mode::Gui);
    record.mode = Mode::Terminal;
    record.identity = Some("named-agent".into());
    let restored: Record = serde_json::from_str(&serde_json::to_string(&record).unwrap()).unwrap();
    assert_eq!(restored.mode, Mode::Terminal);
    assert_eq!(restored.identity.as_deref(), Some("named-agent"));
    assert!(restored.fork_at(2).is_none());
}

#[test]
fn a_listing_reads_a_session_as_it_was_last_written() {
    let scratch = Scratch::new("session-listed");
    let store = scratch.store();
    let mut record = source();
    record.id = store.create_session().unwrap();
    store.save_session(&record).unwrap();
    let listed = store.sessions();
    assert_eq!(listed[0].title, "Project");
    assert_eq!(listed[0].preview, "excluded");

    record.title = "Renamed project".into();
    record.items.push(ChatItem::Agent("a later answer".into()));
    store.save_session(&record).unwrap();
    let listed = store.sessions();
    assert_eq!(listed.len(), 1);
    assert_eq!(listed[0].title, "Renamed project");
    assert_eq!(listed[0].preview, "a later answer");
    assert_eq!(listed[0].sent_at, record.sent_at);
}

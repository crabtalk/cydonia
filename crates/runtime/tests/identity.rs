use cydonia_acp::proto::SessionConfigOptionValue;
use cydonia_runtime::identity::{Shelf, Store as _};
use protocol::{
    agent::{Avatar, Identity},
    choices::Choices,
};
use std::path::PathBuf;

fn choices() -> Choices {
    let mut choices = Choices {
        mode: Some("plan".into()),
        ..Choices::default()
    };
    choices.config.insert(
        "model".into(),
        SessionConfigOptionValue::ValueId {
            value: "opus".into(),
        },
    );
    choices.config.insert(
        "thinking".into(),
        SessionConfigOptionValue::Boolean { value: true },
    );
    choices
}

#[test]
fn a_handle_is_the_name_lowercased_with_runs_of_anything_else_one_dash() {
    assert_eq!(Identity::handle_for("Alice"), "alice");
    assert_eq!(
        Identity::handle_for("  Claude Code (Opus)! "),
        "claude-code-opus"
    );
    assert_eq!(Identity::handle_for("--x--"), "x");
    assert_eq!(Identity::handle_for("…"), "agent");
}

#[test]
fn a_new_identity_mints_a_v7_id_and_reads_back_whole() {
    let made = Shelf::create(Identity::new(
        "Alice",
        PathBuf::from("/repos/a"),
        "claude-acp",
        choices(),
    ))
    .unwrap();
    assert_eq!(made.handle, "alice");
    let id = uuid::Uuid::parse_str(&made.id).unwrap();
    assert_eq!(id.get_version_num(), 7);
    assert_eq!(made.avatar, Avatar::from(id));
    assert_eq!(Shelf::all(), vec![made]);
}

#[test]
fn a_taken_handle_is_suffixed() {
    let first = Shelf::create(Identity::new(
        "Alice",
        PathBuf::from("/repos/a"),
        "claude-acp",
        choices(),
    ))
    .unwrap();
    let second = Shelf::create(Identity::new(
        "alice",
        PathBuf::from("/repos/b"),
        "codex-acp",
        choices(),
    ))
    .unwrap();
    assert_eq!(first.handle, "alice");
    assert_eq!(second.handle, "alice-2");
    assert_ne!(first.id, second.id);
}

#[test]
fn a_chosen_handle_is_kept_apart_from_the_name() {
    let made = Shelf::create(Identity {
        handle: "Reviewer Bot".into(),
        ..Identity::new("Neon", PathBuf::from("/repos/a"), "claude-acp", choices())
    })
    .unwrap();
    assert_eq!(made.handle, "reviewer-bot");
    assert_eq!(made.name, "Neon");
}

#[test]
fn renaming_moves_the_identity_and_keeps_its_id() {
    let mut alice = Shelf::create(Identity::new(
        "Alice",
        PathBuf::from("/repos/a"),
        "claude-acp",
        choices(),
    ))
    .unwrap();
    Shelf::create(Identity::new(
        "Bob",
        PathBuf::from("/repos/a"),
        "claude-acp",
        choices(),
    ))
    .unwrap();
    assert!(!Shelf::rename(&mut alice, "bob"));
    assert_eq!(alice.handle, "alice");
    assert!(Shelf::rename(&mut alice, "ally"));
    assert!(!Shelf::holds("alice"));
    let moved = Shelf::all()
        .into_iter()
        .find(|identity| identity.handle == "ally")
        .unwrap();
    assert_eq!(moved, alice);
    assert_eq!(moved.former, ["alice"]);

    assert!(Shelf::rename(&mut alice, "alice"));
    assert_eq!(alice.former, ["ally"]);
}

#[test]
fn removing_frees_the_handle() {
    Shelf::create(Identity::new(
        "Alice",
        PathBuf::from("/repos/a"),
        "claude-acp",
        choices(),
    ))
    .unwrap();
    Shelf::remove("alice");
    assert!(!Shelf::holds("alice"));
    assert!(Shelf::all().is_empty());
}

#[test]
fn an_avatar_is_written_as_hex_and_rerolls_to_another() {
    let avatar = Avatar(u64::MAX);
    assert_eq!(String::from(avatar), "ffffffffffffffff");
    assert_eq!(Avatar::try_from(String::from(avatar)), Ok(avatar));
    assert_ne!(Avatar::random(), Avatar::random());
}

#[test]
fn an_identity_runs_the_program_its_acp_names_by_registry_id_or_name() {
    let identity = Identity::new("Alice", PathBuf::from("/repos/a"), "claude-acp", choices());
    let program = |name: &str, id: Option<&str>| protocol::agent::Agent {
        name: name.into(),
        id: id.map(Into::into),
        command: String::new(),
        args: Vec::new(),
        env: Default::default(),
    };
    assert!(identity.runs(&program("Claude Agent", Some("claude-acp"))));
    assert!(identity.runs(&program("claude-acp", None)));
    assert!(!identity.runs(&program("Codex", Some("codex-acp"))));
}

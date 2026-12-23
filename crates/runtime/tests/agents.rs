use artifact::{session::mode::Mode, testing::Scratch};
use cydonia_runtime::{Runtime, preferences};
use protocol::{
    agent::{Agent, Identity},
    agents::{self, Handler as _},
    choices::{Choices, Offers},
    session::Opening,
    sessions::Handler as _,
    team::Team,
};
use serde_json::json;
use std::path::Path;

fn alice(scratch: &Scratch) -> Identity {
    Identity::new(
        "Alice",
        scratch.path().to_path_buf(),
        "test",
        Choices::default(),
    )
}

fn program() -> Agent {
    Agent {
        name: "test".into(),
        id: None,
        command: "/usr/bin/false".into(),
        args: Vec::new(),
        env: Default::default(),
    }
}

fn open(runtime: &mut Runtime, cwd: &Path, identity: Option<&Identity>) -> u64 {
    runtime.open(Opening {
        entry: program(),
        cwd: cwd.to_path_buf(),
        mode: Mode::Gui,
        preferences: Some(Choices::default()),
        seed: None,
        identity: identity.map(|identity| identity.id.clone()),
    })
}

#[test]
fn a_taken_handle_is_refused_and_changes_nothing() {
    let scratch = Scratch::config_home("agents-taken");
    let mut runtime = Runtime::load();
    let made = runtime.create(alice(&scratch)).unwrap();
    let mut asked = alice(&scratch);
    asked.handle = "alice".to_owned();
    assert!(runtime.create(asked).is_err());
    let unnamed = runtime.create(alice(&scratch)).unwrap();
    assert_ne!(unnamed.handle, made.handle);

    let mut taking = unnamed.clone();
    taking.name = "Bob".to_owned();
    taking.handle = made.handle.clone();
    assert!(runtime.update(taking).is_err());
    assert_eq!(runtime.roster().identity(&unnamed.id), Some(&unnamed));

    assert!(agents::Handler::remove(&mut runtime, made.id.clone()));
    let kept = Runtime::load().roster().identities;
    assert_eq!(kept, [unnamed]);
}

/// A pick in a session run as an identity on its program is the identity's,
/// and every session's held as it. Any other session's is its program's
/// default in the project.
#[test]
fn a_picked_mode_is_kept_by_whoever_the_session_runs_as() {
    let scratch = Scratch::config_home("agents-pick");
    let cwd = scratch.path();
    let mut runtime = Runtime::load();
    let offers: Offers = serde_json::from_value(json!({
        "modes": {
            "currentModeId": "ask",
            "availableModes": [
                { "id": "ask", "name": "Ask" },
                { "id": "plan", "name": "Plan" },
                { "id": "code", "name": "Code" },
            ],
        },
    }))
    .unwrap();
    runtime.offers.remember(cwd, &program(), offers).unwrap();
    let identity = runtime.create(alice(&scratch)).unwrap();
    let picked = open(&mut runtime, cwd, Some(&identity));
    let beside = open(&mut runtime, cwd, Some(&identity));
    let plain = open(&mut runtime, cwd, None);

    assert!(runtime.set_mode(picked, "plan".into()));
    assert!(!runtime.set_mode(picked, "unoffered".into()));
    let mode = |runtime: &Runtime, session| {
        let state = runtime.session(session).unwrap();
        state.preferences.mode.clone()
    };
    assert_eq!(mode(&runtime, beside).as_deref(), Some("plan"));
    assert_eq!(mode(&runtime, plain), None);

    assert!(runtime.set_mode(plain, "code".into()));
    assert_eq!(mode(&runtime, picked).as_deref(), Some("plan"));
    runtime.settle_writes();
    let default = preferences::load(cwd, &program(), None);
    assert_eq!(default.mode.as_deref(), Some("code"));
    let kept = Runtime::load().roster();
    let kept = kept.identity(&identity.id).unwrap();
    assert_eq!(kept.choices.mode.as_deref(), Some("plan"));
}

#[test]
fn an_identity_is_in_one_team_and_leaves_it_when_removed() {
    let scratch = Scratch::config_home("agents-teams");
    let mut runtime = Runtime::load();
    let alice = runtime.create(alice(&scratch)).unwrap().id;
    let first = runtime.create_team(Team::new(" ")).unwrap();
    let second = runtime.create_team(Team::new("Reviewers")).unwrap();
    assert!(!first.name.trim().is_empty());

    assert!(runtime.place(alice.clone(), Some(first.id.clone()), 0));
    assert!(runtime.place(alice.clone(), Some(second.id.clone()), usize::MAX));
    assert!(!runtime.place(alice.clone(), Some("gone".into()), 0));
    assert!(!runtime.place("gone".into(), Some(first.id.clone()), 0));
    let held = |runtime: &Runtime, team: &Team| runtime.roster().team(&team.id).unwrap().clone();
    assert!(held(&runtime, &first).agents.is_empty());
    assert_eq!(held(&runtime, &second).agents, std::slice::from_ref(&alice));

    let mut edited = second.clone();
    edited.name = String::new();
    edited.description = "Review every change.".into();
    runtime.update_team(edited).unwrap();
    assert!(runtime.move_team(second.id.clone(), 0));
    let kept = Runtime::load().roster();
    assert_eq!(kept.teams, runtime.roster().teams);
    assert_eq!(kept.teams[0].id, second.id);
    assert_eq!(kept.teams[0].name, "Reviewers");
    assert_eq!(kept.teams[0].description, "Review every change.");
    assert_eq!(kept.teams[0].agents, std::slice::from_ref(&alice));

    assert!(agents::Handler::remove(&mut runtime, alice));
    assert!(runtime.delete_team(first.id.clone()));
    assert!(!runtime.delete_team(first.id));
    let kept = Runtime::load().roster().teams;
    assert_eq!(kept.len(), 1);
    assert!(kept[0].agents.is_empty());
}

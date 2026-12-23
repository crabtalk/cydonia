use artifact::{session::mode::Mode, testing::Scratch};
use cydonia_runtime::{Runtime, preferences};
use protocol::{
    agent::{Agent, Identity},
    agents::{self, Handler as _},
    choices::{Choices, Offers},
    session::Opening,
    sessions::Handler as _,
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

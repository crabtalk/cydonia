//! Agents whose own CLI speaks ACP, found where they are installed.

use cydonia_acp::agents::program::Program;
use protocol::agent::Agent;
use std::path::PathBuf;

fn everywhere(program: Program) -> Option<PathBuf> {
    Some(PathBuf::from("/opt/bin").join(program.native()?.0))
}

#[test]
fn a_program_on_the_path_runs_its_own_cli_and_an_adapter_never_stands_in() {
    let found = Agent::found(&[], everywhere);
    let opencode = found
        .iter()
        .find(|agent| agent.program() == Some(Program::OpenCode))
        .unwrap();
    assert_eq!(opencode.command, "/opt/bin/opencode");
    assert_eq!(opencode.args, ["acp"]);
    assert_eq!(opencode.id.as_deref(), Some("opencode"));
    let antigravity = found
        .iter()
        .find(|agent| agent.program() == Some(Program::Antigravity))
        .unwrap();
    assert_eq!(antigravity.command, "/opt/bin/agy");
    assert_eq!(antigravity.args, ["acp"]);
    let grok = found
        .iter()
        .find(|agent| agent.program() == Some(Program::Grok))
        .unwrap();
    assert_eq!(grok.command, "/opt/bin/grok");
    assert_eq!(grok.args, ["agent", "stdio"]);
    // Their CLIs do not speak ACP: a separate adapter does.
    for adapter in [Program::Claude, Program::Codex, Program::Pi] {
        assert!(found.iter().all(|agent| agent.program() != Some(adapter)));
    }
}

#[test]
fn a_program_an_entry_already_names_is_left_to_it() {
    let held = Agent {
        name: "Mine".into(),
        id: None,
        command: "/usr/local/bin/opencode".into(),
        args: vec!["acp".into()],
        env: Default::default(),
    };
    let found = Agent::found(std::slice::from_ref(&held), everywhere);
    assert!(
        found
            .iter()
            .all(|agent| agent.program() != Some(Program::OpenCode))
    );
    assert!(Agent::found(&[], |_| None).is_empty());
}

use artifact::testing::Scratch;
use cydonia_acp::agents::program::Program;
use cydonia_runtime::usage::{self, Logs};
use protocol::project::Tokens;

#[test]
fn spend_comes_from_the_agents_logs() {
    let project_scratch = Scratch::new("project");
    let project = project_scratch.path().canonicalize().unwrap();
    let home_scratch = Scratch::new("home");
    let home = home_scratch.path().canonicalize().unwrap();
    let today = chrono::Local::now().date_naive();
    let at = chrono::Utc::now().to_rfc3339();

    let folder: String = project
        .to_string_lossy()
        .chars()
        .map(|ch| if ch.is_ascii_alphanumeric() { ch } else { '-' })
        .collect();
    let claude = home.join("claude");
    std::fs::create_dir_all(claude.join(&folder)).unwrap();
    let message = format!(
        r#"{{"type":"assistant","timestamp":"{at}","requestId":"r1","message":{{"id":"m1","model":"claude-opus-5-5","usage":{{"input_tokens":2,"output_tokens":3,"cache_read_input_tokens":40,"cache_creation_input_tokens":5}}}}}}"#
    );
    // The same message twice, as a split message and a resumed copy write it.
    std::fs::write(
        claude.join(&folder).join("s.jsonl"),
        format!("{message}\n{message}\n"),
    )
    .unwrap();

    let codex = home.join("codex").join("2026").join("10").join("07");
    std::fs::create_dir_all(&codex).unwrap();
    let total = |input: u64, cached: u64, output: u64| {
        format!(
            r#"{{"timestamp":"{at}","type":"event_msg","payload":{{"type":"token_count","info":{{"total_token_usage":{{"input_tokens":{input},"cached_input_tokens":{cached},"output_tokens":{output}}}}}}}}}"#
        )
    };
    std::fs::write(
        codex.join("rollout-a.jsonl"),
        [
            format!(
                r#"{{"type":"session_meta","payload":{{"cwd":"{}"}}}}"#,
                project.display()
            ),
            r#"{"type":"turn_context","payload":{"model":"gpt-5.5"}}"#.to_owned(),
            total(100, 60, 10),
            total(250, 160, 30),
        ]
        .join("\n")
            + "\n",
    )
    .unwrap();

    let logs = Logs {
        claude: Some(claude),
        codex: Some(home.join("codex")),
        grok: None,
    };
    let stores = [artifact::project::fs::Project::new(&project)];
    let read = || {
        logs.index(&stores[0]).unwrap();
        usage::read(&stores, 7, today).unwrap()
    };
    let summary = read();
    assert_eq!(summary.days.len(), 7);
    let tokens = |model: &str| {
        summary
            .spend
            .iter()
            .find(|spend| spend.model == model)
            .unwrap()
            .tokens
    };
    assert_eq!(
        tokens("claude-opus-5-5"),
        Tokens {
            input: 2,
            output: 3,
            cache_read: 40,
            cache_write: 5,
        }
    );
    assert_eq!(
        tokens("gpt-5.5"),
        Tokens {
            input: 90,
            output: 30,
            cache_read: 160,
            cache_write: 0,
        }
    );

    // Read again, nothing is counted twice; appended, only the new line is.
    let again = read();
    assert_eq!(again.spend, summary.spend);
    let log = codex.join("rollout-a.jsonl");
    let mut text = std::fs::read_to_string(&log).unwrap();
    text.push('\n');
    text.push_str(&total(300, 200, 40));
    text.push('\n');
    std::fs::write(&log, text).unwrap();
    let grown = read();
    let gpt = grown
        .spend
        .iter()
        .find(|spend| spend.model == "gpt-5.5")
        .unwrap()
        .tokens;
    assert_eq!((gpt.input, gpt.output, gpt.cache_read), (100, 40, 200));
    let _ = std::fs::remove_dir_all(&project);
    let _ = std::fs::remove_dir_all(&home);
}

#[test]
fn a_codex_run_is_found_by_its_directory_and_start() {
    let project_scratch = Scratch::new("project");
    let project = project_scratch.path().canonicalize().unwrap();
    let elsewhere = Scratch::new("elsewhere");
    let home_scratch = Scratch::new("home");
    let sessions = home_scratch.path().join("sessions");
    let now = chrono::Utc::now();
    let day = sessions.join(chrono::Local::now().format("%Y/%m/%d").to_string());
    std::fs::create_dir_all(&day).unwrap();
    let thread = |name: &str,
                  id: &str,
                  cwd: &std::path::Path,
                  source: &str,
                  began: chrono::DateTime<chrono::Utc>| {
        std::fs::write(
            day.join(format!("rollout-{name}.jsonl")),
            format!(
                "{{\"type\":\"session_meta\",\"payload\":{{\"id\":\"{id}\",\"timestamp\":\"{}\",\"cwd\":\"{}\",\"source\":{source}}}}}\n",
                began.to_rfc3339(),
                cwd.display()
            ),
        )
        .unwrap();
    };
    let since = std::time::SystemTime::from(now);
    let at = |seconds| now + chrono::Duration::seconds(seconds);
    let cli = "\"cli\"";
    thread("before", "before", &project, cli, at(-600));
    thread("other", "other", elsewhere.path(), cli, at(1));
    thread("taken", "taken", &project, cli, at(2));
    thread("app", "app", &project, "\"vscode\"", at(2));
    thread("sub", "sub", &project, "{\"subagent\":\"review\"}", at(2));
    thread("ours", "ours", &project, cli, at(3));
    let logs = Logs {
        claude: None,
        codex: Some(sessions),
        grok: None,
    };
    assert_eq!(logs.codex_threads(&project, since, &["taken"]), ["ours"]);
    thread("later", "later", &project, cli, at(9));
    assert_eq!(logs.codex_threads(&project, since, &["taken"]).len(), 2);
    assert!(
        logs.codex_threads(&project, since, &["taken", "ours", "later"])
            .is_empty()
    );
}

/// Grok refuses to resume a session it never wrote, and to start one under an
/// id it holds.
#[test]
fn a_grok_session_is_written_where_either_version_keeps_it() {
    let home = Scratch::new("grok-home");
    let env = [("GROK_HOME".into(), home.path().display().to_string())].into();
    let logs = Logs::of(&env);
    assert!(logs.unwritten(Program::Grok, "one"));
    std::fs::create_dir_all(home.path().join("agent-host/sessions/one")).unwrap();
    std::fs::create_dir_all(home.path().join("sessions/%2Frepos%2Fa/two")).unwrap();
    assert!(!logs.unwritten(Program::Grok, "one"));
    assert!(!logs.unwritten(Program::Grok, "two"));
    assert!(logs.unwritten(Program::Grok, "three"));
}

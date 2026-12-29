//! What the user has open and selected, as an agent is told it.

use artifact::{
    kind::Kind,
    session::{chat::ChatItem, mode::Mode},
    testing::Scratch,
};
use cydonia_runtime::{Runtime, agent::acp, testing::agent};
use futures::FutureExt as _;
use protocol::{
    focus,
    session::Opening,
    sessions::Handler as _,
    window::{Selected, Viewed},
};
use std::time::Duration;

/// Answers a prompt with the blocks after its first.
const AGENT: &str = r#"
import json, sys
def say(message):
    print(json.dumps({'jsonrpc': '2.0', **message}), flush=True)
for line in sys.stdin:
    req = json.loads(line)
    method, params = req.get('method'), req.get('params')
    if 'id' not in req:
        continue
    if method == 'initialize':
        result = {'protocolVersion': 1, 'authMethods': [], 'agentCapabilities': {}}
    elif method == 'session/new':
        result = {'sessionId': 'one'}
    elif method == 'session/prompt':
        told = '\n'.join(block['text'] for block in params['prompt'][1:])
        say({'method': 'session/update', 'params': {'sessionId': 'one', 'update': {
            'sessionUpdate': 'agent_message_chunk',
            'content': {'type': 'text', 'text': told}}}})
        result = {'stopReason': 'end_turn'}
    say({'id': req['id'], 'result': result})
"#;

#[test]
fn a_prompt_carries_what_is_open_and_selected() {
    let scratch = Scratch::config_home("app-pages");
    acp::runtime().block_on(async {
        let mut runtime = Runtime::load();
        let window = runtime.windows.attach();
        runtime.windows.serve::<focus::Service>(window, |request| {
            let answer = match request {
                focus::Request::pages { .. } => focus::Response::pages(vec![Viewed {
                    server: "tracker".into(),
                    title: "My issues".into(),
                    says: "TRK-218 is open".into(),
                }]),
                focus::Request::selected {} => focus::Response::selected(vec![Selected {
                    project: "/projects/launch".into(),
                    kind: Kind::Film,
                    number: Some(12),
                    what: "shot 3, Cards".into(),
                }]),
                _ => focus::Response::shown(Vec::new()),
            };
            async { Ok(answer) }.boxed()
        });
        let id = runtime.open(Opening {
            entry: agent("/usr/bin/python3", &["-u", "-c", AGENT]),
            cwd: scratch.path().to_path_buf(),
            mode: Mode::Gui,
            preferences: None,
            seed: Some("take this one".into()),
            identity: None,
        });
        let wake = runtime.waker();
        tokio::time::timeout(Duration::from_secs(10), async {
            loop {
                runtime.poll();
                if runtime.session(id).unwrap().settled().is_some() {
                    return;
                }
                wake.notified().await;
            }
        })
        .await
        .expect("the turn never ended");

        let [ChatItem::User(sent), ChatItem::Agent(told), ..] =
            runtime.session(id).unwrap().items.as_slice()
        else {
            panic!("no turn");
        };
        assert_eq!(sent, "take this one");
        for said in [
            "tracker",
            "My issues",
            "TRK-218 is open",
            "film #12",
            "shot 3, Cards",
        ] {
            assert!(told.contains(said), "{told}");
        }
    });
}

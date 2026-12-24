//! A session keeping up with the user's MCP servers, and an agent asking for
//! one more.

use artifact::{
    session::{chat::ChatItem, mode::Mode},
    testing::Scratch,
};
use cydonia_runtime::{
    Runtime,
    agent::{acp, mcp::McpServer},
    gateway::Gateway,
    testing::agent,
};
use futures::FutureExt as _;
use mcp::{Server, testing::refused, tool::Outcome, tools};
use protocol::{servers, session::Opening, sessions::Handler as _};
use serde_json::{Value, json};
use std::{
    path::PathBuf,
    sync::{Arc, Mutex},
    time::Duration,
};

/// Notes each session it opens with the servers it is given, and answers a
/// prompt with its process id. Loads no session where told to refuse.
const AGENT: &str = r#"
import json, os, sys
log, refuses = sys.argv[1], sys.argv[2] == 'refuse'
def say(message):
    print(json.dumps({'jsonrpc': '2.0', **message}), flush=True)
for line in sys.stdin:
    req = json.loads(line)
    method, params = req.get('method'), req.get('params')
    if 'id' not in req:
        continue
    if method in ('session/new', 'session/load'):
        with open(log, 'a') as f:
            names = [server['name'] for server in params['mcpServers']]
            f.write(json.dumps([method, params.get('sessionId'), names]) + '\n')
    if method == 'initialize':
        result = {'protocolVersion': 1, 'authMethods': [], 'agentCapabilities': {
            'loadSession': True, 'mcpCapabilities': {'http': True}}}
    elif method == 'session/new':
        result = {'sessionId': 'kept'}
    elif method == 'session/load' and refuses:
        say({'id': req['id'], 'error': {'code': -32002, 'message': 'missing'}})
        continue
    elif method == 'session/load':
        result = {}
    elif method == 'session/prompt':
        say({'method': 'session/update', 'params': {'sessionId': 'kept', 'update': {
            'sessionUpdate': 'agent_message_chunk',
            'content': {'type': 'text', 'text': str(os.getpid())}}}})
        result = {'stopReason': 'end_turn'}
    say({'id': req['id'], 'result': result})
"#;

/// A session of [`AGENT`] with one turn behind it, and what the agent noted.
struct Open {
    runtime: Runtime,
    id: u64,
    log: PathBuf,
}

impl Open {
    async fn new(scratch: &Scratch, how: &str) -> Self {
        let log = scratch.path().join("log");
        let mut runtime = Runtime::load();
        let id = runtime.open(Opening {
            entry: agent(
                "/usr/bin/python3",
                &["-u", "-c", AGENT, log.to_str().unwrap(), how],
            ),
            cwd: scratch.path().to_path_buf(),
            mode: Mode::Gui,
            preferences: None,
            seed: Some("first".into()),
            identity: None,
        });
        let mut open = Self { runtime, id, log };
        open.settle().await;
        open
    }

    async fn settle(&mut self) {
        let wake = self.runtime.waker();
        tokio::time::timeout(Duration::from_secs(10), async {
            loop {
                self.runtime.poll();
                if self.runtime.session(self.id).unwrap().settled().is_some() {
                    return;
                }
                wake.notified().await;
            }
        })
        .await
        .expect("the turn never ended");
    }

    async fn send(&mut self, text: &str) {
        self.runtime.send(self.id, text.into());
        self.settle().await;
    }

    /// Each session the agent opened: how, which one, and the user's servers.
    fn opened(&self) -> Vec<Value> {
        std::fs::read_to_string(&self.log)
            .unwrap()
            .lines()
            .map(|line| serde_json::from_str(line).unwrap())
            .collect()
    }

    /// What was sent, and what answered each.
    fn said(&self) -> (Vec<String>, Vec<String>) {
        let items = &self.runtime.session(self.id).unwrap().items;
        let sent = items.iter().filter_map(|item| match item {
            ChatItem::User(text) => Some(text.clone()),
            _ => None,
        });
        let answered = items.iter().filter_map(|item| match item {
            ChatItem::Agent(text) => Some(text.clone()),
            _ => None,
        });
        (sent.collect(), answered.collect())
    }
}

fn added(name: &str) {
    let server = McpServer::parse(name, &format!("http://127.0.0.1:9/{name}")).unwrap();
    Gateway::get().put(server, None).unwrap();
}

#[test]
fn an_open_session_gets_a_server_added_since_with_its_next_message() {
    let scratch = Scratch::config_home("servers-added");
    acp::runtime().block_on(async {
        let mut open = Open::new(&scratch, "load").await;
        open.send("second").await;
        assert_eq!(open.opened(), [json!(["session/new", null, []])]);

        added("up");
        open.send("third").await;
        assert_eq!(
            open.opened()[1..],
            [json!(["session/load", "kept", ["up"]])]
        );
        let (sent, answered) = open.said();
        assert_eq!(sent, ["first", "second", "third"]);
        assert_eq!(answered[0], answered[1]);
        assert_ne!(answered[1], answered[2]);

        // Once is enough for one change.
        open.send("fourth").await;
        assert_eq!(open.opened().len(), 2);
    });
}

#[test]
fn a_conversation_that_does_not_load_goes_on_with_the_agent_it_had() {
    let scratch = Scratch::config_home("servers-refused");
    acp::runtime().block_on(async {
        let mut open = Open::new(&scratch, "refuse").await;
        added("up");
        open.send("second").await;
        open.send("third").await;
        let methods: Vec<_> = open.opened().iter().map(|held| held[0].clone()).collect();
        assert_eq!(methods, ["session/new", "session/load"]);
        let (sent, answered) = open.said();
        assert_eq!(sent, ["first", "second", "third"]);
        assert!(answered.iter().all(|pid| *pid == answered[0]));

        // The agent that went on still answers to being stopped and started.
        open.runtime.close(open.id);
        open.runtime.unarchive(open.id);
        assert!(!open.runtime.session(open.id).unwrap().live());
    });
}

/// What the tool `name` answers `args` with, `runtime` polled until it does.
fn call(runtime: &mut Runtime, name: &'static str, args: Value, session: Option<&str>) -> Outcome {
    let session = session.map(str::to_owned);
    let call = std::thread::spawn(move || {
        let server = Server::new().mount(&tools::servers::TOOLS);
        server.call_from(name, args, None, session.as_deref())
    });
    while !call.is_finished() {
        runtime.poll();
        std::thread::sleep(Duration::from_millis(10));
    }
    call.join().unwrap()
}

#[test]
fn an_agent_can_only_ask_for_a_server() {
    let _home = Scratch::config_home("servers-asked");
    let mut runtime = Runtime::load();
    runtime.serve_tools();
    let up = json!({ "name": "up", "url": "http://127.0.0.1:9/up" });

    refused(call(&mut runtime, "mcp_add", up.clone(), None));

    let asked = Arc::new(Mutex::new(Vec::new()));
    let window = runtime.windows.attach();
    let asks = asked.clone();
    runtime
        .windows
        .serve::<servers::Service>(window, move |request| {
            if let servers::Request::suggest { name, url, .. } = request {
                asks.lock().unwrap().push((name, url));
            }
            async { Ok(servers::Response::suggest(Ok(()))) }.boxed()
        });
    assert!(call(&mut runtime, "mcp_add", up.clone(), None).is_ok());
    let wanted = ("up".to_owned(), "http://127.0.0.1:9/up".to_owned());
    assert_eq!(*asked.lock().unwrap(), [wanted]);
    assert_eq!(Gateway::get().servers(), []);

    // One the user has is not asked for again, and its name is not taken.
    added("up");
    assert!(call(&mut runtime, "mcp_add", up, None).is_ok());
    let other = json!({ "name": "up", "url": "http://127.0.0.1:9/other" });
    refused(call(&mut runtime, "mcp_add", other, None));
    assert_eq!(asked.lock().unwrap().len(), 1);
}

#[test]
fn a_session_that_asks_is_given_its_servers_again() {
    let scratch = Scratch::config_home("servers-refresh");
    let runtime = acp::runtime();
    let mut open = runtime.block_on(Open::new(&scratch, "load"));
    open.runtime.serve_tools();
    let record = open.runtime.mint_record(open.id).unwrap();
    let answer = call(&mut open.runtime, "mcp_refresh", json!({}), Some(&record)).ok();
    assert_eq!(answer.unwrap().data.unwrap()["refreshes"], json!(true));
    assert_eq!(open.opened().len(), 1);
    runtime.block_on(open.send("second"));
    let opened = open.opened();
    assert_eq!(opened.len(), 2);
    assert_eq!(opened[1][1], json!("kept"));
}

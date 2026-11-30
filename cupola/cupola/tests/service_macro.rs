//! A service defined with `cupola::service!`, answered and called over a
//! memory wire.

mod fixture;

use cupola::{Client, Emitter, Server};
use fixture::attach;
use futures::{FutureExt as _, StreamExt as _};
use serde::{Deserialize, Serialize};

#[derive(Debug, PartialEq, Serialize, Deserialize)]
pub struct Said(String);

cupola::service! {
    pub service echo {
        const NAME = "echo";
        type Event = Said;
        type Snapshot = Vec<String>;
        fn say(text: String, times: usize) -> usize;
    }
}

struct Echo {
    said: Vec<String>,
    emitter: Emitter<echo::Service>,
}

impl echo::Handler for Echo {
    fn say(&mut self, text: String, times: usize) -> usize {
        for _ in 0..times {
            self.emitter.emit(&Said(text.clone())).unwrap();
            self.said.push(text.clone());
        }
        self.said.len()
    }

    fn snapshot(&mut self) -> Vec<String> {
        self.said.clone()
    }
}

#[tokio::test]
async fn every_event_a_call_emits_arrives_before_its_response() {
    let (server, runner) = Server::new(1);
    tokio::spawn(runner);
    let echo = Echo {
        said: Vec::new(),
        emitter: server.emitter::<echo::Service>(),
    };
    server.register::<echo::Service, _, _>(echo::answer(echo));
    let (client, runner) = Client::new(1);
    tokio::spawn(runner);
    let _link = attach(&client, &server);

    let echo = echo::Client::from(client.service::<echo::Service>());
    let mut events = echo.events();
    assert_eq!(echo.say("hi".into(), 3).await.unwrap(), 3);

    for _ in 0..3 {
        let event = events.next().now_or_never().flatten().unwrap().unwrap();
        assert_eq!(event, Said("hi".into()));
    }
}

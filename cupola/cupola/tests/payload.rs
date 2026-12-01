//! Payloads whose types use serde attributes a non-self-describing encoding
//! cannot read back, carried by a `service!` over a memory wire.

mod fixture;

use cupola::{Client, Emitter, Server};
use fixture::attach;
use futures::{FutureExt as _, StreamExt as _};
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Note {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub id: Option<String>,
    pub value: Value,
    pub after: u32,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum Value {
    Text(String),
    Number(u64),
    Pair { left: String, right: u64 },
}

cupola::service! {
    pub service notes {
        const NAME = "notes";
        type Event = Note;
        type Snapshot = Vec<Note>;
        fn keep(note: Note) -> Note;
    }
}

struct Notes {
    kept: Vec<Note>,
    emitter: Emitter<notes::Service>,
}

impl notes::Handler for Notes {
    fn keep(&mut self, note: Note) -> Note {
        self.emitter.emit(&note).unwrap();
        self.kept.push(note.clone());
        note
    }

    fn snapshot(&mut self) -> Vec<Note> {
        self.kept.clone()
    }
}

#[tokio::test]
async fn a_request_its_response_and_its_event_arrive_whole() {
    let (server, runner) = Server::new(1);
    tokio::spawn(runner);
    let handler = Notes {
        kept: Vec::new(),
        emitter: server.emitter::<notes::Service>(),
    };
    server.register::<notes::Service, _, _>(notes::answer(handler));
    let (client, runner) = Client::new(1);
    tokio::spawn(runner);
    let _link = attach(&client, &server);

    let notes = notes::Client::from(client.service::<notes::Service>());
    let mut events = notes.events();
    let sent = [
        Note {
            id: None,
            value: Value::Text("text".into()),
            after: 1,
        },
        Note {
            id: Some("kept".into()),
            value: Value::Number(7),
            after: 2,
        },
        Note {
            id: None,
            value: Value::Pair {
                left: "left".into(),
                right: 3,
            },
            after: 3,
        },
    ];
    for note in &sent {
        assert_eq!(&notes.keep(note.clone()).await.unwrap(), note);
        let event = events.next().now_or_never().flatten().unwrap().unwrap();
        assert_eq!(&event, note);
    }
    assert_eq!(notes.snapshot().await.unwrap(), sent);
}

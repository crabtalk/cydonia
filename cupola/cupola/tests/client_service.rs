//! Services a client registers, called by the server and by the server's own
//! handlers.

use crate::fixture::attach;
use cupola::{Client, Error, Server, Service};
use futures::{StreamExt as _, channel::mpsc};
use serde::{Deserialize, Serialize};
use std::time::Duration;

struct Shout;

#[derive(Debug, PartialEq, Serialize, Deserialize)]
enum Ask {
    Shout(String),
    Fail,
}

impl Service for Shout {
    const NAME: &'static str = "shout";
    type Request = Ask;
    type Response = String;
    type Event = String;
}

/// Answered by the server, by asking the client's [`Shout`].
struct Relay;

impl Service for Relay {
    const NAME: &'static str = "relay";
    type Request = String;
    type Response = String;
    type Event = ();
}

struct Unregistered;

impl Service for Unregistered {
    const NAME: &'static str = "unregistered";
    type Request = ();
    type Response = ();
    type Event = ();
}

fn server() -> Server {
    let (server, runner) = Server::new(1);
    tokio::spawn(runner);
    server
}

fn shouting_client() -> Client {
    let (client, runner) = Client::new(1);
    tokio::spawn(runner);
    client.register::<Shout, _, _>(|ask| async move {
        match ask {
            Ask::Shout(text) => Ok(text.to_uppercase()),
            Ask::Fail => anyhow::bail!("asked to fail"),
        }
    });
    client
}

#[tokio::test]
async fn the_server_calls_a_service_the_client_registered() {
    let server = server();
    let client = shouting_client();
    let _link = attach(&client, &server);

    let shout = server.service::<Shout>();
    let answer = shout.request(&Ask::Shout("hello".into())).await.unwrap();
    assert_eq!(answer, "HELLO");
}

#[tokio::test]
async fn a_client_handler_error_reaches_the_server() {
    let server = server();
    let client = shouting_client();
    let _link = attach(&client, &server);

    let error = server
        .service::<Shout>()
        .request(&Ask::Fail)
        .await
        .unwrap_err();
    match error {
        Error::Remote { service, message } => {
            assert_eq!(service, "shout");
            assert_eq!(message, "asked to fail");
        }
        other => panic!("expected a remote error, got {other:?}"),
    }
}

#[tokio::test]
async fn a_service_the_client_lacks_is_named() {
    let server = server();
    let client = shouting_client();
    let _link = attach(&client, &server);

    let error = server
        .service::<Unregistered>()
        .request(&())
        .await
        .unwrap_err();
    assert!(matches!(error, Error::NoService(name) if name == "unregistered"));
}

#[tokio::test]
async fn the_server_receives_the_client_events() {
    let server = server();
    let client = shouting_client();
    let _link = attach(&client, &server);

    let mut events = server.service::<Shout>().events();
    client.emitter::<Shout>().emit(&"up".to_owned()).unwrap();
    assert_eq!(events.next().await.unwrap().unwrap(), "up");
}

#[tokio::test]
async fn a_call_made_while_the_client_is_detached_completes_after_reattach() {
    let server = server();
    let client = shouting_client();
    let (wire, client_side, server_side) = attach(&client, &server);
    wire.sever();
    client_side.await.unwrap();
    server_side.await.unwrap();

    let shout = server.service::<Shout>();
    let answer = tokio::spawn(async move { shout.request(&Ask::Shout("later".into())).await });
    let _link = attach(&client, &server);
    assert_eq!(answer.await.unwrap().unwrap(), "LATER");
}

#[tokio::test]
async fn a_server_handler_forwards_to_a_client_service() {
    let server = server();
    let shout = server.service::<Shout>();
    server.register::<Relay, _, _>(move |text| {
        let shout = shout.clone();
        async move { Ok(shout.request(&Ask::Shout(text)).await?) }
    });
    let client = shouting_client();
    let _link = attach(&client, &server);

    let answer = client
        .service::<Relay>()
        .request(&"through".to_owned())
        .await
        .unwrap();
    assert_eq!(answer, "THROUGH");
}

#[tokio::test]
async fn an_attachment_ends_with_its_connection_and_not_with_the_next() {
    let server = server();
    let (attached, mut attachments) = mpsc::unbounded();
    server.register_attached::<Relay, _, _>(move |text, attachment| {
        let _ = attached.unbounded_send(attachment);
        async move { Ok(text) }
    });
    let client = shouting_client();
    let relay = client.service::<Relay>();

    let (wire, client_side, server_side) = attach(&client, &server);
    relay.request(&"first".to_owned()).await.unwrap();
    let first = attachments.next().await.unwrap();
    wire.sever();
    client_side.await.unwrap();
    server_side.await.unwrap();
    first.ended().await;

    let _link = attach(&client, &server);
    relay.request(&"second".to_owned()).await.unwrap();
    let second = attachments.next().await.unwrap();
    let still = tokio::time::timeout(Duration::from_millis(50), second.ended()).await;
    assert!(still.is_err());
}

#[tokio::test]
async fn a_request_sent_over_an_attachment_is_not_resent_after_it_ends() {
    let server = server();
    let (attached, mut attachments) = mpsc::unbounded();
    server.register_attached::<Relay, _, _>(move |text, attachment| {
        let _ = attached.unbounded_send(attachment);
        async move { Ok(text) }
    });
    let (client, runner) = Client::new(1);
    tokio::spawn(runner);
    let (asked, mut asks) = mpsc::unbounded();
    client.register::<Shout, _, _>(move |ask| {
        let _ = asked.unbounded_send(ask);
        async { Ok(String::new()) }
    });
    let shout = server.service::<Shout>();

    let (wire, client_side, server_side) = attach(&client, &server);
    client
        .service::<Relay>()
        .request(&"attach".to_owned())
        .await
        .unwrap();
    let attachment = attachments.next().await.unwrap();
    wire.sever();
    let lost = shout.send_over(&Ask::Shout("lost".into()), &attachment);
    client_side.await.unwrap();
    server_side.await.unwrap();
    assert!(matches!(lost.await, Err(Error::Detached)));
    assert!(matches!(
        shout
            .send_over(&Ask::Shout("late".into()), &attachment)
            .await,
        Err(Error::Detached)
    ));

    let _link = attach(&client, &server);
    shout.request(&Ask::Shout("next".into())).await.unwrap();
    assert_eq!(asks.next().await, Some(Ask::Shout("next".into())));
}

/// Events kept for a client that is away are dropped once they pass the
/// limit. It follows the server afresh when it is back, and what is sent then
/// reaches it.
#[tokio::test]
async fn a_client_away_past_what_is_kept_finds_the_server_started_afresh() {
    let server = server();
    let client = shouting_client();
    let (wire, client_side, server_side) = attach(&client, &server);
    let mut events = client.service::<Shout>().events();
    let shouts = server.emitter::<Shout>();
    shouts.emit(&"before".to_owned()).unwrap();
    assert_eq!(events.next().await.unwrap().unwrap(), "before");
    wire.sever();
    client_side.await.unwrap();
    server_side.await.unwrap();

    let mebibyte = "x".repeat(1 << 20);
    for _ in 0..20 {
        shouts.emit(&mebibyte).unwrap();
    }
    let _link = attach(&client, &server);
    assert!(matches!(events.next().await, Some(Err(Error::Restarted))));
    server
        .service::<Shout>()
        .request(&Ask::Shout("back".into()))
        .await
        .unwrap();
    shouts.emit(&"after".to_owned()).unwrap();
    assert_eq!(events.next().await.unwrap().unwrap(), "after");
}

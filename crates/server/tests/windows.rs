use cupola::{Client, Server, memory::Wire};
use cydonia_server::machine::Machine;
use protocol::{browser, focus, window::Served, windows};
use runtime::windows::Windows;
use std::time::Duration;

/// Which controller a `focus` call reached, or why none did.
async fn reached(windows: &Windows) -> Result<usize, String> {
    let asked = windows.call::<focus::Service>(focus::Request::shown {})?;
    match asked.await? {
        focus::Response::shown(shown) => Ok(shown.len()),
        _ => Err("another operation".to_owned()),
    }
}

#[tokio::test]
async fn a_controller_serves_what_it_attached_with_until_its_connection_ends() {
    let (server, runner) = Server::new(protocol::VERSION);
    tokio::spawn(runner);
    let machine = Machine::load(&server);
    let windows = machine.with(|runtime| runtime.windows.clone());

    let (client, runner) = Client::new(protocol::VERSION);
    tokio::spawn(runner);
    client.register::<focus::Service, _, _>(|_| async { Ok(focus::Response::shown(Vec::new())) });
    let (wire, near, far) = Wire::pair();
    let attached = client.clone();
    let client_side = tokio::spawn(async move { attached.attach(near).await });
    let server_side = tokio::spawn(async move { server.attach(far).await });

    assert!(reached(&windows).await.is_err());
    let controller = windows::Client::from(client.service::<windows::Service>())
        .attach(vec![Served::Focus])
        .await
        .unwrap();
    assert_eq!(reached(&windows).await, Ok(0));
    assert!(
        windows
            .call::<browser::Service>(browser::Request::Snapshot)
            .is_err()
    );

    wire.sever();
    client_side.await.unwrap().unwrap();
    server_side.await.unwrap().unwrap();
    let detached = async {
        while windows
            .call::<focus::Service>(focus::Request::shown {})
            .is_ok()
        {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    };
    tokio::time::timeout(Duration::from_secs(5), detached)
        .await
        .unwrap_or_else(|_| panic!("controller {controller} still attached"));
}

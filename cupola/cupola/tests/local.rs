//! The local transport over stand-in programs: `cat`, which hands every byte
//! back, and a shell exiting with the proxy's no-daemon code.

#![cfg(unix)]

use std::{ffi::OsString, path::PathBuf, time::Duration};

use cupola::{
    Client,
    client::{
        local::Local,
        platform::Platform,
        session::{Exit, Mode, Transport},
        ssh::Delegate,
    },
    server::proxy::NO_DAEMON,
    services::ping::Ping,
};
use futures::{FutureExt as _, future::BoxFuture};

const WAIT: Duration = Duration::from_secs(10);

/// Runs `program` with `args` as the proxy.
struct Program {
    program: &'static str,
    args: Vec<OsString>,
}

impl Delegate for Program {
    fn name(&self) -> &str {
        "program"
    }

    fn version(&self) -> &str {
        "0"
    }

    fn version_args(&self) -> Vec<OsString> {
        Vec::new()
    }

    fn proxy_args(&self, _: Mode) -> Vec<OsString> {
        self.args.clone()
    }

    fn binary(&self, _: Platform) -> BoxFuture<'static, anyhow::Result<PathBuf>> {
        futures::future::ready(Ok(PathBuf::from(self.program))).boxed()
    }

    fn ask(&self, _: String) -> BoxFuture<'static, Option<String>> {
        futures::future::ready(None).boxed()
    }
}

#[tokio::test]
async fn the_child_carries_envelopes_both_ways() {
    let local = Local::new(Program {
        program: "cat",
        args: Vec::new(),
    });
    let link = local.open(Mode::Start).await.unwrap();
    let (client, runner) = Client::new(1);
    tokio::spawn(runner);
    client.register::<Ping, _, _>(|()| async { Ok(()) });
    let attached = client.clone();
    tokio::spawn(async move { attached.attach(link.connection).await });
    let ping = client.service::<Ping>();
    tokio::time::timeout(WAIT, ping.request(&()))
        .await
        .unwrap()
        .unwrap();
}

#[tokio::test]
async fn the_no_daemon_code_exits_as_no_daemon() {
    let local = Local::new(Program {
        program: "sh",
        args: vec!["-c".into(), format!("exit {NO_DAEMON}").into()],
    });
    let link = local.open(Mode::Reconnect).await.unwrap();
    let exit = tokio::time::timeout(WAIT, link.exit).await.unwrap();
    assert_eq!(exit, Exit::NoDaemon);
}

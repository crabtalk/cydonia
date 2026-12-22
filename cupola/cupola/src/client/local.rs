//! A [`Transport`] to a server on this machine: every open starts the server
//! binary as a [`proxy`](crate::server::proxy) in a child process, whose stdin
//! and stdout are the connection.

use std::{path::PathBuf, sync::Mutex};

use anyhow::Context as _;
use futures::{FutureExt as _, future::BoxFuture};

use crate::client::{
    platform::Platform,
    session::{Link, Mode, Transport},
    ssh::Delegate,
};

/// The server binary [`Delegate::binary`] hands out for this machine, asked
/// for on the first [`Transport::open`] and kept after.
pub struct Local<D> {
    delegate: D,
    program: Mutex<Option<PathBuf>>,
}

impl<D: Delegate> Local<D> {
    pub fn new(delegate: D) -> Self {
        Self {
            delegate,
            program: Mutex::new(None),
        }
    }

    async fn program(&self) -> anyhow::Result<PathBuf> {
        if let Some(program) = self.program.lock().unwrap().clone() {
            return Ok(program);
        }
        let platform = Platform::local().context("no server is built for this machine")?;
        let program = self.delegate.binary(platform).await?;
        *self.program.lock().unwrap() = Some(program.clone());
        Ok(program)
    }

    async fn open_link(&self, mode: Mode) -> anyhow::Result<Link> {
        let program = self.program().await?;
        let mut command = async_process::Command::new(program);
        command.args(self.delegate.proxy_args(mode));
        Link::proxy(command)
    }
}

impl<D: Delegate> Transport for Local<D> {
    fn open(&self, mode: Mode) -> BoxFuture<'_, anyhow::Result<Link>> {
        self.open_link(mode).boxed()
    }
}

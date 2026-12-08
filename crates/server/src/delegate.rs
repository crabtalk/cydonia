//! What a Cydonia client hands Cupola to reach cydonia-server: its name,
//! version and commands, the binary for a platform, and ssh's prompts,
//! answered by whoever holds the [`Prompt`] receiver.

use crate::{NAME, VERSION, cmd::Command, release::Release};
use anyhow::Context as _;
use cupola::client::{platform::Platform, session::Mode, ssh};
use futures::{
    FutureExt as _,
    channel::{
        mpsc::{self, UnboundedReceiver, UnboundedSender},
        oneshot,
    },
    future::BoxFuture,
};
use std::{ffi::OsString, path::PathBuf, thread};

const CACHE_DIR: &str = "servers";

pub struct Delegate {
    prompts: UnboundedSender<Prompt>,
}

/// One of ssh's password or 2FA prompts, waiting for its answer. Dropped
/// unanswered, or answered `None`, it cancels the connection.
pub struct Prompt {
    pub text: String,
    pub answer: oneshot::Sender<Option<String>>,
}

impl Delegate {
    /// The delegate, and where its prompts arrive.
    pub fn new() -> (Self, UnboundedReceiver<Prompt>) {
        let (prompts, receiver) = mpsc::unbounded();
        (Self { prompts }, receiver)
    }

    /// For this machine's platform, the `cydonia-server` beside the running
    /// executable where there is one. Otherwise the [`Release`] for
    /// `platform`, cached in the data directory's `servers/`.
    fn resolve(platform: Platform) -> anyhow::Result<PathBuf> {
        if Platform::local() == Some(platform) {
            let beside = std::env::current_exe()?.with_file_name(NAME);
            if beside.is_file() {
                return Ok(beside);
            }
        }
        let cache = runtime::config::data_dir()?.join(CACHE_DIR);
        Release::new(platform).fetch(&cache)
    }
}

impl ssh::Delegate for Delegate {
    fn name(&self) -> &str {
        NAME
    }

    fn version(&self) -> &str {
        VERSION
    }

    fn version_args(&self) -> Vec<OsString> {
        Command::Version.args()
    }

    fn proxy_args(&self, mode: Mode) -> Vec<OsString> {
        Command::Proxy(mode).args()
    }

    fn binary(&self, platform: Platform) -> BoxFuture<'static, anyhow::Result<PathBuf>> {
        let (sender, receiver) = oneshot::channel();
        thread::spawn(move || {
            let _ = sender.send(Self::resolve(platform));
        });
        async move { receiver.await.context("the server binary was lost")? }.boxed()
    }

    fn ask(&self, prompt: String) -> BoxFuture<'static, Option<String>> {
        let (answer, answered) = oneshot::channel();
        let sent = self.prompts.unbounded_send(Prompt {
            text: prompt,
            answer,
        });
        async move {
            sent.ok()?;
            answered.await.ok().flatten()
        }
        .boxed()
    }
}

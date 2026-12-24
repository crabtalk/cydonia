//! Signing in to a server over OAuth, and what is kept of it.

use crate::config;
use anyhow::{Context as _, Result, anyhow};
use rmcp::transport::auth::{
    AuthError, AuthorizationManager, AuthorizationRequest, CredentialStore, OAuthState,
    StoredCredentials,
};
use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
    sync::{Mutex, PoisonError},
};
use tokio::sync::oneshot;
use url::Url;

/// Every sign-in, by the URL of its server. Readable by its owner alone.
const FILE: &str = "mcp-tokens.json";

/// Held over every read and write of [`FILE`].
static LOCK: Mutex<()> = Mutex::new(());

type Kept = BTreeMap<String, StoredCredentials>;

/// What is kept of the sign-in to one server.
#[derive(Clone)]
pub(super) struct Vault {
    server: String,
}

impl Vault {
    pub(super) fn new(server: String) -> Self {
        Self { server }
    }

    pub(super) fn held(&self) -> Result<Option<StoredCredentials>> {
        let _held = LOCK.lock().unwrap_or_else(PoisonError::into_inner);
        Ok(Self::read(&Self::path()?)?.remove(&self.server))
    }

    pub(super) fn forget(&self) -> Result<()> {
        self.change(|kept| {
            kept.remove(&self.server);
        })
    }

    fn path() -> Result<PathBuf> {
        Ok(config::dir()?.join(FILE))
    }

    fn read(path: &Path) -> Result<Kept> {
        match std::fs::read(path) {
            Ok(body) => {
                serde_json::from_slice(&body).with_context(|| format!("reading {}", path.display()))
            }
            Err(why) if why.kind() == std::io::ErrorKind::NotFound => Ok(Kept::new()),
            Err(why) => Err(why.into()),
        }
    }

    fn change(&self, change: impl FnOnce(&mut Kept)) -> Result<()> {
        let _held = LOCK.lock().unwrap_or_else(PoisonError::into_inner);
        let path = Self::path()?;
        let mut kept = Self::read(&path)?;
        change(&mut kept);
        artifact::fs::save_private(&path, serde_json::to_vec_pretty(&kept)?)
            .with_context(|| format!("writing {}", path.display()))
    }
}

#[async_trait::async_trait]
impl CredentialStore for Vault {
    async fn load(&self) -> Result<Option<StoredCredentials>, AuthError> {
        self.held().map_err(kept_badly)
    }

    async fn save(&self, credentials: StoredCredentials) -> Result<(), AuthError> {
        self.change(|kept| {
            kept.insert(self.server.clone(), credentials);
        })
        .map_err(kept_badly)
    }

    async fn clear(&self) -> Result<(), AuthError> {
        self.forget().map_err(kept_badly)
    }
}

fn kept_badly(why: anyhow::Error) -> AuthError {
    AuthError::CredentialStoreError(format!("{why:#}"))
}

/// A sign-in begun.
pub struct SignIn {
    /// The server's page, for a browser.
    pub url: String,
    /// What came of it, once the browser is back. Dropping it gives the
    /// sign-in up.
    pub done: oneshot::Receiver<Result<(), String>>,
}

/// A sign-in waiting for the browser to come back.
pub(super) struct Login {
    vault: Vault,
    oauth: OAuthState,
    done: oneshot::Sender<Result<(), String>>,
}

impl Login {
    /// Register with `server`'s authorization server, answering the OAuth
    /// `state` the browser will bring back to `callback`.
    pub(super) async fn begin(server: &str, callback: Url) -> Result<(String, Self, SignIn)> {
        let vault = Vault::new(server.to_owned());
        let mut manager = AuthorizationManager::new(server).await?;
        manager.set_credential_store(vault.clone());
        let mut oauth = OAuthState::Unauthorized(manager);
        oauth
            .start_authorization(
                AuthorizationRequest::new(callback)
                    .with_client_name("Cydonia")
                    .with_application_type("native")
                    .with_initial_scope_selection(),
            )
            .await?;
        let url = oauth.get_authorization_url().await?;
        let state = Url::parse(&url)?
            .query_pairs()
            .find(|(key, _)| key == "state")
            .map(|(_, value)| value.into_owned())
            .context("the server's sign-in page takes no state")?;
        let (done, landed) = oneshot::channel();
        Ok((
            state,
            Self { vault, oauth, done },
            SignIn { url, done: landed },
        ))
    }

    pub(super) fn server(&self) -> &str {
        &self.vault.server
    }

    pub(super) fn is_abandoned(&self) -> bool {
        self.done.is_closed()
    }

    /// Trade what `callback` carries for tokens and keep them.
    pub(super) async fn finish(mut self, callback: &Url) -> Result<()> {
        let refused = callback
            .query_pairs()
            .find(|(key, _)| key == "error_description")
            .or_else(|| callback.query_pairs().find(|(key, _)| key == "error"))
            .map(|(_, why)| why.into_owned());
        let landed = match refused {
            Some(why) => Err(why),
            None => self
                .oauth
                .handle_callback_url(callback.as_str())
                .await
                .map_err(|why| why.to_string()),
        };
        let _ = self.done.send(landed.clone());
        landed.map_err(|why| anyhow!(why))
    }
}

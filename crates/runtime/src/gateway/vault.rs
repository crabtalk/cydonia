//! What is kept of the user's servers that is secret: each sign-in, and the
//! headers a server's requests carry.

use crate::config;
use anyhow::{Context as _, Result};
use rmcp::transport::auth::{
    self, AuthError, AuthorizationManager, CredentialStore, StoredCredentials,
};
use serde::{Deserialize, Serialize};
use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
    sync::{Arc, Mutex, PoisonError},
};

/// Under the config directory. Readable by its owner alone.
const FILE: &str = "mcp-tokens.json";

/// Held over every read and write of [`FILE`].
static LOCK: Mutex<()> = Mutex::new(());

#[derive(Default, Serialize, Deserialize)]
#[serde(default)]
pub(super) struct Kept {
    /// By the URL of the server signed in to.
    sign_ins: BTreeMap<String, StoredCredentials>,
    /// By the server's name in `mcp.toml`.
    pub headers: BTreeMap<String, BTreeMap<String, String>>,
}

impl Kept {
    pub(super) fn read() -> Result<Self> {
        let _held = LOCK.lock().unwrap_or_else(PoisonError::into_inner);
        Self::at(&Self::path()?)
    }

    pub(super) fn change(change: impl FnOnce(&mut Self)) -> Result<()> {
        let _held = LOCK.lock().unwrap_or_else(PoisonError::into_inner);
        let path = Self::path()?;
        let mut kept = Self::at(&path)?;
        change(&mut kept);
        artifact::fs::save_private(&path, serde_json::to_vec_pretty(&kept)?)
            .with_context(|| format!("writing {}", path.display()))
    }

    fn path() -> Result<PathBuf> {
        Ok(config::dir()?.join(FILE))
    }

    fn at(path: &Path) -> Result<Self> {
        match std::fs::read(path) {
            Ok(body) => {
                serde_json::from_slice(&body).with_context(|| format!("reading {}", path.display()))
            }
            Err(why) if why.kind() == std::io::ErrorKind::NotFound => Ok(Self::default()),
            Err(why) => Err(why.into()),
        }
    }
}

/// What is kept of the sign-in to one server, by its URL.
#[derive(Clone)]
pub(super) struct Vault {
    pub server: String,
}

impl Vault {
    /// The server's OAuth, its sign-in kept here.
    ///
    /// `AuthorizationManager::new` refuses a name that resolves to a reserved
    /// address. A proxy in fake-IP mode answers every name with one, in
    /// `198.18.0.0/15`. The client used here connects to any address a name
    /// resolves to, internal ones included.
    pub(super) async fn manager(self) -> Result<AuthorizationManager, AuthError> {
        let http = Arc::new(auth::default_oauth_http_client()?);
        let mut manager =
            AuthorizationManager::new_with_oauth_http_client(self.server.as_str(), http).await?;
        manager.set_credential_store(self);
        Ok(manager)
    }

    pub(super) fn held(&self) -> Result<Option<StoredCredentials>> {
        Ok(Kept::read()?.sign_ins.remove(&self.server))
    }

    pub(super) fn forget(&self) -> Result<()> {
        Kept::change(|kept| {
            kept.sign_ins.remove(&self.server);
        })
    }
}

#[async_trait::async_trait]
impl CredentialStore for Vault {
    async fn load(&self) -> Result<Option<StoredCredentials>, AuthError> {
        self.held().map_err(kept_badly)
    }

    async fn save(&self, credentials: StoredCredentials) -> Result<(), AuthError> {
        Kept::change(|kept| {
            kept.sign_ins.insert(self.server.clone(), credentials);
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

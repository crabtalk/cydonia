//! Signing in to a server over OAuth.

use crate::gateway::vault::Vault;
use anyhow::{Context as _, Result, anyhow};
use rmcp::transport::auth::{AuthError, AuthorizationManager, AuthorizationRequest, OAuthState};
use tokio::sync::oneshot;
use url::Url;

/// What asking to sign in comes to.
pub enum Asked {
    Begun(SignIn),
    /// The server registers no client by itself: the user makes one there and
    /// gives its ID.
    ClientId,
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
    /// Go to `server`'s authorization server as `client`, or registering as a
    /// new client without one, and answer the OAuth `state` the browser will
    /// bring back to `callback`. `None` where it registers none.
    pub(super) async fn begin(
        server: &str,
        client: Option<&str>,
        callback: Url,
    ) -> Result<Option<(String, Self, SignIn)>> {
        let vault = Vault {
            server: server.to_owned(),
        };
        let mut manager = AuthorizationManager::new(server).await?;
        manager.set_credential_store(vault.clone());
        let mut oauth = OAuthState::Unauthorized(manager);
        let mut request = AuthorizationRequest::new(callback)
            .with_client_name("Cydonia")
            .with_application_type("native")
            .with_initial_scope_selection();
        if let Some(client) = client {
            request = request.with_preregistered_client(client);
        }
        match oauth.start_authorization(request).await {
            Err(AuthError::RegistrationFailed(_)) => return Ok(None),
            begun => begun?,
        }
        let url = oauth.get_authorization_url().await?;
        let state = Url::parse(&url)?
            .query_pairs()
            .find(|(key, _)| key == "state")
            .map(|(_, value)| value.into_owned())
            .context("the server's sign-in page takes no state")?;
        let (done, landed) = oneshot::channel();
        Ok(Some((
            state,
            Self { vault, oauth, done },
            SignIn { url, done: landed },
        )))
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

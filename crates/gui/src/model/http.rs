//! The HTTP client gpui fetches through, for an image with a web address.

use crate::model::media;
use bezel::gpui::{
    BackgroundExecutor,
    http_client::{
        AsyncBody, HttpClient, RedirectPolicy, RequestTimeout, Response, Url,
        http::{HeaderValue, Request},
    },
};
use futures::{AsyncReadExt as _, FutureExt as _, future::BoxFuture};
use std::time::Duration;

/// How long a request without a timeout of its own may take.
const TIMEOUT: Duration = Duration::from_secs(30);

/// Each request runs on the background executor, its response read whole, up
/// to [`media::FETCH_LIMIT`]. A status of 400 and up is a response, not an
/// error.
pub struct Client {
    agent: ureq::Agent,
    executor: BackgroundExecutor,
}

impl Client {
    pub fn new(executor: BackgroundExecutor) -> Self {
        let agent = ureq::Agent::config_builder()
            .http_status_as_error(false)
            .build()
            .new_agent();
        Self { agent, executor }
    }
}

impl HttpClient for Client {
    fn user_agent(&self) -> Option<&HeaderValue> {
        None
    }

    fn proxy(&self) -> Option<&Url> {
        None
    }

    fn send(
        &self,
        request: Request<AsyncBody>,
    ) -> BoxFuture<'static, anyhow::Result<Response<AsyncBody>>> {
        let agent = self.agent.clone();
        self.executor
            .spawn(async move {
                let (parts, mut body) = request.into_parts();
                let mut sent = Vec::new();
                body.read_to_end(&mut sent).await?;
                let redirects = match parts.extensions.get::<RedirectPolicy>() {
                    None | Some(RedirectPolicy::NoFollow) => 0,
                    Some(RedirectPolicy::FollowLimit(limit)) => *limit,
                    Some(RedirectPolicy::FollowAll) => 10,
                };
                let timeout = parts
                    .extensions
                    .get::<RequestTimeout>()
                    .map_or(TIMEOUT, |timeout| timeout.0);
                let request = agent
                    .configure_request(Request::from_parts(parts, sent))
                    .max_redirects(redirects)
                    .max_redirects_will_error(false)
                    .timeout_global(Some(timeout))
                    .build();
                let (parts, mut body) = agent.run(request)?.into_parts();
                let received = body.with_config().limit(media::FETCH_LIMIT).read_to_vec()?;
                Ok(Response::from_parts(parts, AsyncBody::from(received)))
            })
            .boxed()
    }
}

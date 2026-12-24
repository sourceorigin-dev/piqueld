//! The GitHub App's push webhooks. A delivery is authenticated by its
//! HMAC-SHA256 signature, made with the app's webhook secret, and then only
//! hints that the repository it names moved: sync lists the branches itself,
//! so a delivery cannot choose what deploys.
use super::{ApplicationError, ApplicationService};
use crate::github::webhook::Signature;

/// Why a delivery was refused.
#[derive(Debug, thiserror::Error)]
pub enum WebhookError {
    /// The signature is missing, malformed, or wrong, or no GitHub App with a
    /// webhook secret is connected. These are indistinguishable to callers.
    #[error("the webhook signature does not verify")]
    Unauthorized,
    /// The secret could not be read.
    #[error(transparent)]
    Unavailable(#[from] ApplicationError),
}

/// What a verified delivery did.
#[derive(Debug, Eq, PartialEq)]
pub enum Delivery {
    /// A push to a repository applications read: sync lists its branches
    /// soon.
    Push,
    /// Any other event, such as GitHub's `ping`, which changes nothing.
    Ignored,
}

impl ApplicationService {
    /// Verifies a delivery from the GitHub App to `host`, the request's `Host`
    /// header, signed by `signature`, and, when it is a `push`, as its
    /// `X-GitHub-Event` says, hints sync to list the repository it names for
    /// every application reading it. Only the repository's name is read from
    /// the body.
    ///
    /// # Errors
    /// Returns `Unauthorized` unless the signature verifies with the app's
    /// webhook secret, or `Unavailable` when it cannot be read.
    pub async fn receive_webhook(
        &self,
        host: Option<&str>,
        signature: Option<&str>,
        push: bool,
        body: &[u8],
    ) -> Result<Delivery, WebhookError> {
        let received_ms = piqueld_store::now_ms();
        let signature = signature
            .and_then(Signature::parse)
            .ok_or(WebhookError::Unauthorized)?;
        let secret = (self.sources.github())
            .webhook_secret()
            .await
            .map_err(ApplicationError::from)?
            .ok_or(WebhookError::Unauthorized)?;
        let notification = signature
            .verify(&secret, push, body)
            .map_err(|crate::github::webhook::InvalidSignature| WebhookError::Unauthorized)?;
        let delivery = match notification {
            Some(event) if self.hint_sync(&event).await? => Delivery::Push,
            _ => Delivery::Ignored,
        };
        self.note_github_delivery(received_ms, host);
        Ok(delivery)
    }

    /// Serves deliveries on `listener`, the webhook socket while ingress
    /// serves webhooks, until `cancellation`.
    pub(super) async fn serve_webhooks(
        &self,
        listener: Option<tokio::net::UnixListener>,
        cancellation: tokio_util::sync::CancellationToken,
    ) {
        let Some(listener) = listener else {
            return;
        };
        let router = self.clone().webhook_router();
        if let Err(error) = axum::serve(listener, router)
            .with_graceful_shutdown(cancellation.cancelled_owned())
            .await
        {
            log_error!(ERROR, error, "webhook listener failed");
        }
    }
}

/// Largest delivery accepted, in bytes. GitHub's push payloads are far
/// smaller unless a push carries thousands of commits.
pub const WEBHOOK_BODY_LIMIT: usize = 1024 * 1024;

#[cfg(test)]
mod tests;

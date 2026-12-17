//! The GitHub App's push webhooks. A delivery is authenticated by its
//! HMAC-SHA256 signature, made with the app's webhook secret, and then only
//! hints that the repository it names moved: sync lists the branches itself,
//! so a delivery cannot choose what deploys.
use super::{ApplicationError, ApplicationService};
use crate::github::Repository;
use serde::Deserialize;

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

/// What a push delivery says, of which only the repository is read.
#[derive(Deserialize)]
struct Push {
    /// The repository pushed to.
    repository: PushedRepository,
}

/// The repository a push names.
#[derive(Deserialize)]
struct PushedRepository {
    /// Its `owner/name`.
    full_name: String,
}

/// A delivery's `X-Hub-Signature-256` header, `sha256=<64 hex digits>`: the
/// HMAC-SHA256 of its body under the app's webhook secret.
struct Signature([u8; 32]);

impl Signature {
    /// Parses the header value, or `None` when it is malformed.
    fn parse(header: &str) -> Option<Self> {
        let nibble = |digit: u8| {
            char::from(digit)
                .to_digit(16)
                .and_then(|value| u8::try_from(value).ok())
        };
        let (pairs, []) = header.strip_prefix("sha256=")?.as_bytes().as_chunks::<2>() else {
            return None;
        };
        let digest = pairs
            .iter()
            .map(|&[high, low]| Some(nibble(high)? << 4 | nibble(low)?))
            .collect::<Option<Vec<_>>>()?;
        Some(Self(digest.try_into().ok()?))
    }

    /// The signature of `body` under `secret`.
    #[cfg_attr(
        dylint_lib = "standard_lints",
        expect(map_err_ignore, reason = "the error is the digest itself")
    )]
    fn of(secret: &[u8], body: &[u8]) -> Result<Self, openssl::error::ErrorStack> {
        let key = openssl::pkey::PKey::hmac(secret)?;
        let digest = openssl::sign::Signer::new(openssl::hash::MessageDigest::sha256(), &key)?
            .sign_oneshot_to_vec(body)?;
        Ok(Self(
            digest
                .try_into()
                .map_err(|_| openssl::error::ErrorStack::get())?,
        ))
    }

    /// Whether this signs `body` under `secret`, compared in constant time.
    fn verifies(&self, secret: &[u8], body: &[u8]) -> bool {
        match Self::of(secret, body) {
            Ok(expected) => openssl::memcmp::eq(&expected.0, &self.0),
            Err(error) => {
                log_error!(ERROR, error, "webhook signature could not be computed");
                false
            }
        }
    }
}

/// The header form, `sha256=<hex>`, for tests sending deliveries.
#[cfg(test)]
impl std::fmt::Display for Signature {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str("sha256=")?;
        self.0
            .iter()
            .try_for_each(|byte| write!(formatter, "{byte:02x}"))
    }
}

impl ApplicationService {
    /// Verifies a delivery from the GitHub App, signed by `signature`, and,
    /// when it is a `push`, as its `X-GitHub-Event` says, hints sync to list
    /// the repository it names for every application reading it. Only the
    /// repository's name is read from the body.
    ///
    /// # Errors
    /// Returns `Unauthorized` unless the signature verifies with the app's
    /// webhook secret, or `Unavailable` when it cannot be read.
    pub async fn receive_webhook(
        &self,
        signature: Option<&str>,
        push: bool,
        body: &[u8],
    ) -> Result<Delivery, WebhookError> {
        let signature = signature
            .and_then(Signature::parse)
            .ok_or(WebhookError::Unauthorized)?;
        let secret = self
            .store
            .github_webhook_secret()
            .await
            .map_err(ApplicationError::from)?
            .ok_or(WebhookError::Unauthorized)?;
        if !signature.verifies(&secret, body) {
            return Err(WebhookError::Unauthorized);
        }
        let delivery = match push
            .then(|| serde_json::from_slice::<Push>(body).ok())
            .flatten()
        {
            Some(push) => self.hint_push(&push).await?,
            None => Delivery::Ignored,
        };
        self.note_github_delivery();
        Ok(delivery)
    }

    /// Hints sync to list the repository `push` names for every application
    /// reading it that deploys on the webhook's pushes.
    ///
    /// # Errors
    /// Returns `Unavailable` when the applications cannot be read.
    async fn hint_push(&self, push: &Push) -> Result<Delivery, WebhookError> {
        let pushed = push.repository.full_name.to_ascii_lowercase();
        let mut hinted = false;
        for application in self
            .store
            .sync_applications()
            .await
            .map_err(ApplicationError::from)?
        {
            if matches!(
                application.connection.sync,
                piqueld_core::sync::RepositorySync::Webhook
            ) && Repository::parse(&application.connection.repository.url)
                .is_some_and(|repository| repository.key() == pushed)
            {
                self.hints.hint(application.id);
                hinted = true;
            }
        }
        Ok(if hinted {
            Delivery::Push
        } else {
            Delivery::Ignored
        })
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

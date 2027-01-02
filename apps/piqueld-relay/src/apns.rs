//! Apple Push Notification service, for the phone app's iOS builds.

use crate::provider::{Delivered, Provider, ProviderError};
use crate::storage;
use axum::http::StatusCode;
use base64::Engine as _;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use openssl::ec::EcKey;
use openssl::ecdsa::EcdsaSig;
use openssl::error::ErrorStack;
use openssl::nid::Nid;
use openssl::pkey::Private;
use parking_lot::Mutex;
use piqueld_core::push::{AlertCategory, DeviceAlert, Platform, ProviderToken};
use reqwest::header::AUTHORIZATION;
use sha2::{Digest as _, Sha256};
use std::time::Duration;

#[cfg(test)]
mod tests;

/// How long a request to Apple may take: less than the ten seconds a daemon
/// waits for the relay, so it hears that only this phone's alert failed.
const REQUEST_TIMEOUT: Duration = Duration::from_secs(5);
/// How long a signed token is used. Apple refuses one older than an hour, and
/// a new one more often than every 20 minutes.
const TOKEN_LIFETIME: Duration = Duration::from_mins(40);
/// How long Apple keeps trying to reach a phone that is off.
const ALERT_LIFETIME: Duration = Duration::from_hours(1);
/// The bytes of each half of an ES256 signature.
const SIGNATURE_HALF: i32 = 32;

/// Why a file holds no key that can sign for Apple.
#[derive(Debug, thiserror::Error)]
pub enum ApnsKeyError {
    /// It isn't an unencrypted elliptic curve private key in PEM.
    #[error("it holds no elliptic curve private key")]
    Unreadable(#[from] ErrorStack),
    /// The key is of a curve ES256 doesn't sign with.
    #[error("its key isn't of the P-256 curve")]
    Curve,
}

/// The key Apple issues a developer team to send its apps' alerts with.
pub struct ApnsKey {
    /// The team that owns the key.
    team: String,
    /// The key's ID.
    id: String,
    /// The key itself.
    key: EcKey<Private>,
}

impl ApnsKey {
    /// The key `id` of `team`, from the `.p8` file Apple offers for download.
    ///
    /// # Errors
    /// `pem` isn't a P-256 private key.
    pub fn new(team: String, id: String, pem: &[u8]) -> Result<Self, ApnsKeyError> {
        let key = EcKey::private_key_from_pem(pem)?;
        if key.group().curve_name() != Some(Nid::X9_62_PRIME256V1) {
            return Err(ApnsKeyError::Curve);
        }
        Ok(Self { team, id, key })
    }

    /// The `Authorization` header's value for a token issued at `now_ms`.
    fn authorization(&self, now_ms: i64) -> Result<String, ErrorStack> {
        let encode = |value: serde_json::Value| URL_SAFE_NO_PAD.encode(value.to_string());
        let signed = format!(
            "{}.{}",
            encode(serde_json::json!({ "alg": "ES256", "kid": self.id })),
            encode(serde_json::json!({ "iss": self.team, "iat": now_ms / 1000 })),
        );
        let signature = EcdsaSig::sign(&Sha256::digest(&signed), &self.key)?;
        let mut halves = signature.r().to_vec_padded(SIGNATURE_HALF)?;
        halves.extend(signature.s().to_vec_padded(SIGNATURE_HALF)?);
        Ok(format!(
            "bearer {signed}.{}",
            URL_SAFE_NO_PAD.encode(halves)
        ))
    }
}

/// A signed token in use.
struct Issued {
    /// The `Authorization` header's value.
    authorization: String,
    /// When it was signed, in Unix milliseconds.
    at_ms: i64,
}

/// Why Apple refused an alert.
#[derive(serde::Deserialize)]
struct Refused {
    /// Apple's name for it, such as `BadDeviceToken`.
    reason: String,
}

/// Delivers alerts through Apple to one app's phones.
pub struct Apns {
    /// Sends the requests.
    client: reqwest::Client,
    /// Signs the tokens.
    key: ApnsKey,
    /// The app's bundle ID.
    topic: String,
    /// The token in use.
    issued: Mutex<Option<Issued>>,
    /// The base URL for [`Platform::Apns`].
    production: String,
    /// The base URL for [`Platform::ApnsSandbox`].
    sandbox: String,
}

impl Apns {
    /// Delivers to the app whose bundle ID is `topic`, authenticating with
    /// `key`.
    ///
    /// # Errors
    /// The HTTP client can't be built.
    pub fn new(key: ApnsKey, topic: String) -> Result<Self, reqwest::Error> {
        Ok(Self {
            client: reqwest::Client::builder()
                .timeout(REQUEST_TIMEOUT)
                .redirect(reqwest::redirect::Policy::none())
                .build()?,
            key,
            topic,
            issued: Mutex::new(None),
            production: "https://api.push.apple.com".to_owned(),
            sandbox: "https://api.sandbox.push.apple.com".to_owned(),
        })
    }

    /// The `Authorization` header's value, signed anew once
    /// [`TOKEN_LIFETIME`] old.
    fn authorization(&self) -> Result<String, ErrorStack> {
        let now = storage::now_ms();
        let mut issued = self.issued.lock();
        if let Some(issued) = &*issued
            && (0..storage::millis(TOKEN_LIFETIME)).contains(&(now - issued.at_ms))
        {
            return Ok(issued.authorization.clone());
        }
        let authorization = self.key.authorization(now)?;
        *issued = Some(Issued {
            authorization: authorization.clone(),
            at_ms: now,
        });
        Ok(authorization)
    }

    /// What the phone shows for `category`: a title and a sentence.
    const fn text(category: AlertCategory) -> (&'static str, &'static str) {
        match category {
            AlertCategory::Test => ("Test alert", "Alerts reach this phone."),
            AlertCategory::DeploymentFailed => {
                ("Deployment failed", "Open piqueld to see what went wrong.")
            }
            AlertCategory::ServiceDegraded => (
                "Service degraded",
                "A service stopped running as deployed. Open piqueld to see which.",
            ),
            AlertCategory::DaemonFailed => (
                "piqueld has a problem",
                "Open piqueld to see what went wrong.",
            ),
            AlertCategory::HeartbeatMissed => (
                "Daemon check-ins stopped",
                "The push relay hasn't heard from piqueld. Check the host and its connection.",
            ),
            AlertCategory::HeartbeatResumed => (
                "Daemon check-ins resumed",
                "The push relay heard from piqueld again.",
            ),
            AlertCategory::Recovered => ("Recovered", "What failed is working again."),
        }
    }

    /// The request body for `alert`. The app reads what is under `body`.
    fn payload(alert: &DeviceAlert) -> serde_json::Value {
        let (title, body) = Self::text(alert.category);
        serde_json::json!({
            "aps": { "alert": { "title": title, "body": body }, "sound": "default" },
            "body": alert,
        })
    }
}

#[async_trait::async_trait]
impl Provider for Apns {
    async fn deliver(
        &self,
        platform: Platform,
        token: &ProviderToken,
        alert: &DeviceAlert,
    ) -> Result<Delivered, ProviderError> {
        let host = match platform {
            Platform::Apns => &self.production,
            Platform::ApnsSandbox => &self.sandbox,
        };
        let expires_ms = storage::now_ms() + storage::millis(ALERT_LIFETIME);
        let response = self
            .client
            .post(format!("{host}/3/device/{}", token.as_str()))
            .header(AUTHORIZATION, self.authorization()?)
            .header("apns-topic", &self.topic)
            .header("apns-push-type", "alert")
            .header("apns-expiration", expires_ms / 1000)
            .json(&Self::payload(alert))
            .send()
            .await
            .map_err(|error| ProviderError::Unreachable(platform, error.without_url()))?;
        let status = response.status();
        if status.is_success() {
            return Ok(Delivered::Accepted);
        }
        let reason = match response.json::<Refused>().await {
            Ok(refused) => refused.reason,
            Err(_) => "no reason".to_owned(),
        };
        if status == StatusCode::GONE || reason == "BadDeviceToken" {
            return Ok(Delivered::Unregistered);
        }
        Err(ProviderError::Refused {
            platform,
            status,
            reason,
        })
    }
}

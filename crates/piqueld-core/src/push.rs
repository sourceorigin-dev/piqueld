//! The push relay's wire contract, shared by the daemon, which enrolls its
//! installation and sends alerts, and `piqueld-relay`, which holds the
//! provider credentials and delivers them to phones.
//!
//! Requests carry only closed enums and validated tokens, and refuse unknown
//! fields. [`paths`] names the endpoints.

use crate::names::string_enum;
use crate::observability::NotificationCategory;
use base64::Engine as _;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use serde::{Deserialize, Serialize};
use std::fmt;

/// The relay the daemon enrolls with unless `[push] relay_url` names another.
pub const DEFAULT_RELAY_URL: &str = "https://push.piqueld.dev";

/// How long the relay keeps an installation after its last authenticated
/// request, other than one to remove it.
pub const IDLE_RETENTION: std::time::Duration = std::time::Duration::from_hours(30 * 24);

/// The relay's paths, relative to its base URL.
pub mod paths {
    /// `POST`: enroll a new installation, with no body.
    pub const INSTALLATIONS: &str = "/v1/installations";
    /// `DELETE`: remove the caller's installation, its subscriptions with it.
    pub const INSTALLATION: &str = "/v1/installation";
    /// `POST`: replace the caller's secret.
    pub const INSTALLATION_SECRET: &str = "/v1/installation/secret";
    /// `PUT`: check in or disarm missed-heartbeat alerts.
    pub const HEARTBEAT: &str = "/v1/installation/heartbeat";
    /// `GET`: list the caller's subscriptions; `POST`: add one for a profile,
    /// or replace the platform and token of the profile's.
    pub const SUBSCRIPTIONS: &str = "/v1/subscriptions";
    /// `DELETE`: remove one of the caller's subscriptions.
    pub const SUBSCRIPTION: &str = "/v1/subscriptions/{subscription}";
    /// `PUT`: replace a subscription's provider token.
    pub const SUBSCRIPTION_TOKEN: &str = "/v1/subscriptions/{subscription}/token";
    /// `POST`: send an [`super::Alert`] to one of the caller's subscriptions.
    pub const SUBSCRIPTION_ALERTS: &str = "/v1/subscriptions/{subscription}/alerts";
    /// `GET`: the relay's liveness.
    pub const HEALTH: &str = "/health";
}

/// Why a token is not one the contract takes.
#[derive(Clone, Debug, Eq, PartialEq, thiserror::Error)]
#[error("the {kind} must be {min} to {max} characters of {alphabet}")]
pub struct TokenError {
    /// What the token is.
    kind: &'static str,
    /// Its fewest characters.
    min: usize,
    /// Its most characters.
    max: usize,
    /// Its characters.
    alphabet: &'static str,
}

/// Declares a validated string token: its length range and alphabet, and
/// whether `Debug` shows it or only that it is set.
macro_rules! tokens {
    ($(
        $(#[doc = $doc:literal])*
        $name:ident($kind:literal, $min:literal..=$max:literal, $alphabet:literal, $allowed:expr, $debug:ident);
    )*) => {$(
        $(#[doc = $doc])*
        #[derive(Clone, Eq, Hash, PartialEq, Deserialize, Serialize, utoipa::ToSchema)]
        #[serde(try_from = "String", into = "String")]
        #[schema(value_type = String)]
        pub struct $name(String);

        impl $name {
            /// The token as text.
            #[must_use]
            pub fn as_str(&self) -> &str {
                &self.0
            }
        }

        impl TryFrom<String> for $name {
            type Error = TokenError;

            fn try_from(value: String) -> Result<Self, TokenError> {
                let allowed: fn(char) -> bool = $allowed;
                if ($min..=$max).contains(&value.len()) && value.chars().all(allowed) {
                    Ok(Self(value))
                } else {
                    Err(TokenError {
                        kind: $kind,
                        min: $min,
                        max: $max,
                        alphabet: $alphabet,
                    })
                }
            }
        }

        impl std::str::FromStr for $name {
            type Err = TokenError;

            fn from_str(value: &str) -> Result<Self, TokenError> {
                Self::try_from(value.to_owned())
            }
        }

        impl From<$name> for String {
            fn from(token: $name) -> Self {
                token.0
            }
        }

        tokens!(@debug $name $debug);
    )*};
    (@debug $name:ident shown) => {
        impl fmt::Debug for $name {
            fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.debug_tuple(stringify!($name)).field(&self.0).finish()
            }
        }

        impl fmt::Display for $name {
            fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str(&self.0)
            }
        }
    };
    (@debug $name:ident redacted) => {
        impl fmt::Debug for $name {
            fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str(concat!(stringify!($name), "(<redacted>)"))
            }
        }
    };
}

/// Whether `c` is in the URL-safe base64 alphabet, without padding.
const fn base64url(c: char) -> bool {
    c.is_ascii_alphanumeric() || c == '-' || c == '_'
}

tokens! {
    /// An installation's identity at the relay: random, chosen by the relay
    /// at enrollment, and unrelated to anything else about the installation.
    InstallationId("installation ID", 16..=64, "URL-safe base64", base64url, shown);
    /// A subscription's identity at the relay: random, chosen by the relay.
    SubscriptionId("subscription ID", 16..=64, "URL-safe base64", base64url, shown);
    /// The daemon's random name for the profile a subscription alerts, which
    /// the relay hands back with each alert so the phone opens that profile.
    /// `Debug` never shows it.
    ProfileKey("profile key", 16..=64, "URL-safe base64", base64url, redacted);
    /// The secret an installation authenticates with. The relay keeps only
    /// its SHA-256 digest; `Debug` never shows it.
    InstallationSecret("installation secret", 32..=128, "URL-safe base64", base64url, redacted);
    /// The token a push provider, such as APNs, addresses a phone's app by.
    /// Only the relay keeps it; `Debug` never shows it.
    ProviderToken("provider token", 32..=512, "letters, digits, '-', '_' and ':'",
        |c| base64url(c) || c == ':', redacted);
}

impl ProfileKey {
    /// The key written from random `bytes`.
    #[must_use]
    pub fn of(bytes: [u8; 16]) -> Self {
        Self(URL_SAFE_NO_PAD.encode(bytes))
    }
}

/// The installation's credential at the relay, which the relay returns once
/// at enrollment. It authenticates as `Authorization: Bearer <id>.<secret>`.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Credential {
    /// The installation.
    pub installation: InstallationId,
    /// Its current secret.
    pub secret: InstallationSecret,
}

impl Credential {
    /// The `Authorization` header's value.
    #[must_use]
    pub fn authorization(&self) -> String {
        format!("Bearer {}.{}", self.installation, self.secret.as_str())
    }

    /// Reads an `Authorization` header's value, `None` unless it is
    /// [`Self::authorization`]'s form.
    #[must_use]
    pub fn from_authorization(header: &str) -> Option<Self> {
        let (installation, secret) = header.strip_prefix("Bearer ")?.split_once('.')?;
        Some(Self {
            installation: installation.parse().ok()?,
            secret: secret.parse().ok()?,
        })
    }
}

/// How often a monitored daemon checks in.
pub const HEARTBEAT_INTERVAL: std::time::Duration = std::time::Duration::from_mins(1);

/// One check-in, or a request to stop monitoring this installation.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Heartbeat {
    /// Increases with every request, including disarms, across daemon restarts.
    pub sequence: i64,
    /// Minutes of silence before alerting, absent to disarm.
    pub misses: Option<u8>,
    /// Phones allowed to receive daemon alerts at this check-in.
    #[serde(default)]
    pub subscriptions: Vec<SubscriptionId>,
}

/// The relay's answer to a secret rotation: the secret to use from now on.
/// The previous secret keeps working until the new one is first used.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Rotated {
    /// The new secret.
    pub secret: InstallationSecret,
}

string_enum! {
    #[serde]
    /// The push provider a subscription's token belongs to.
    pub enum Platform {
        /// Apple Push Notification service, production.
        Apns => "apns",
        /// Apple Push Notification service, its sandbox for development builds.
        ApnsSandbox => "apns_sandbox",
    }
}

/// A phone's request to be alerted for one profile, which the daemon passes
/// to the relay once the phone's user allowed it.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Subscribe {
    /// The profile the alerts are for.
    pub profile: ProfileKey,
    /// The provider of `token`.
    pub platform: Platform,
    /// The phone's provider token.
    pub token: ProviderToken,
}

/// A subscription as the relay lists it, without its provider token.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Subscription {
    /// Its identity.
    pub id: SubscriptionId,
    /// The profile it alerts.
    pub profile: ProfileKey,
    /// Its provider.
    pub platform: Platform,
}

/// A new provider token for a subscription, after the provider rotated it.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct TokenChange {
    /// The new token.
    pub token: ProviderToken,
}

string_enum! {
    #[serde]
    /// What an alert reports.
    pub enum AlertCategory {
        /// A test the user asked for.
        Test => "test",
        /// A deployment failed.
        DeploymentFailed => "deployment_failed",
        /// A service stopped running as deployed.
        ServiceDegraded => "service_degraded",
        /// The daemon itself failed.
        DaemonFailed => "daemon_failed",
        /// The relay stopped hearing from the daemon.
        HeartbeatMissed => "heartbeat_missed",
        /// The daemon checked in after a missed-heartbeat alert.
        HeartbeatResumed => "heartbeat_resumed",
        /// What failed recovered.
        Recovered => "recovered",
    }
}

impl AlertCategory {
    /// How phones are alerted of `category`, `None` when they aren't.
    #[must_use]
    pub const fn of(category: NotificationCategory) -> Option<Self> {
        match category {
            NotificationCategory::BuildFailures | NotificationCategory::DeploymentFailures => {
                Some(Self::DeploymentFailed)
            }
            NotificationCategory::ServiceDegradation => Some(Self::ServiceDegraded),
            NotificationCategory::DaemonFailures => Some(Self::DaemonFailed),
            NotificationCategory::Recovery => Some(Self::Recovered),
            NotificationCategory::Security
            | NotificationCategory::DaemonStarted
            | NotificationCategory::DaemonRolledBack
            | NotificationCategory::DeploymentSucceeded
            | NotificationCategory::UpdateAvailable
            | NotificationCategory::UpdateSucceeded
            | NotificationCategory::UpdateFailed => None,
        }
    }
}

/// An alert the daemon sends to one subscription.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Alert {
    /// What it reports.
    pub category: AlertCategory,
}

/// A phone app's request to the daemon to alert its session, once its user
/// allowed it.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize, utoipa::ToSchema)]
#[serde(deny_unknown_fields)]
pub struct AllowPhoneAlerts {
    /// The provider of `token`.
    pub platform: Platform,
    /// The phone's provider token, which the daemon passes to the relay and
    /// doesn't keep.
    pub token: ProviderToken,
    /// The key from the last answer, to only replace that phone's token:
    /// nothing changes if alerts were turned off since. Absent to turn them
    /// on.
    pub profile: Option<ProfileKey>,
}

/// Whether the caller's session gets alerts on its phone.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize, utoipa::ToSchema)]
pub struct PhoneAlerts {
    /// Whether the installation is registered with a push relay, which
    /// alerts need.
    pub available: bool,
    /// The random key each alert names this session by; absent while it gets
    /// none.
    pub profile: Option<ProfileKey>,
}

/// What the relay hands the push provider for one alert: everything the
/// phone learns from it.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct DeviceAlert {
    /// The profile to open.
    pub profile: ProfileKey,
    /// What it reports.
    pub category: AlertCategory,
}

string_enum! {
    #[serde]
    /// Why the relay refused a request.
    pub enum RelayErrorCode {
        /// No credential, or one the relay doesn't know: 401.
        Unauthorized => "unauthorized",
        /// No such subscription of the caller's installation: 404.
        NotFound => "not_found",
        /// The body isn't one the endpoint takes: 400.
        InvalidRequest => "invalid_request",
        /// The installation holds as many subscriptions as it may: 409.
        SubscriptionLimit => "subscription_limit",
        /// The installation, or enrollment as a whole, sent too many
        /// requests; retry after the `Retry-After` header's seconds: 429.
        RateLimited => "rate_limited",
        /// The provider no longer knows the token, so the relay removed the
        /// subscription: 410.
        Unregistered => "unregistered",
        /// The relay can't reach the provider, has no credentials for it, or
        /// the subscription changed during delivery: 503.
        ProviderUnavailable => "provider_unavailable",
        /// The relay failed: 500.
        Internal => "internal",
    }
}

/// The body of every refusal.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct RelayError {
    /// Why.
    pub code: RelayErrorCode,
    /// The reason in words.
    pub message: String,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn credentials_read_back_from_their_header() {
        let credential = Credential {
            installation: "a".repeat(22).parse().expect("an ID"),
            secret: "b".repeat(43).parse().expect("a secret"),
        };
        assert_eq!(
            Credential::from_authorization(&credential.authorization()),
            Some(credential.clone())
        );
        assert!(!format!("{credential:?}").contains(&"b".repeat(43)));
        for header in ["Basic x", "Bearer nodot", "Bearer a.b", "Bearer ../.."] {
            assert_eq!(Credential::from_authorization(header), None, "{header}");
        }
    }

    #[test]
    fn alerts_take_no_free_text() {
        let alert: Alert =
            serde_json::from_str(r#"{"category":"deployment_failed"}"#).expect("an alert");
        assert_eq!(alert.category, AlertCategory::DeploymentFailed);
        for body in [
            r#"{"category":"deployment_failed","message":"main failed"}"#,
            r#"{"category":"https://daemon.example"}"#,
        ] {
            assert!(serde_json::from_str::<Alert>(body).is_err(), "{body}");
        }
    }
}

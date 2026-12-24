//! The GitHub App piqueld reads private repositories and receives pushes
//! through: starting and finishing GitHub's app manifest flow, which creates
//! it, the app once connected, and how ready its push delivery is.
use crate::api::{
    CheckAction, CheckState, PublicTraffic, SettingSource, SystemCheck, SystemCheckId,
};
use crate::names::validated_string;
use crate::observability::UtcTime;
use serde::{Deserialize, Serialize};
use std::num::NonZeroU16;
use utoipa::ToSchema;

/// GitHub's website, which the app's pages are on.
pub const GITHUB_URL: &str = "https://github.com";
/// Path of the app's webhook deliveries, on the webhook hostname.
pub const WEBHOOK_PATH: &str = "/hooks/github";

validated_string!(
    /// A GitHub account or organization login, such as `example`.
    GithubLogin,
    GithubLoginError,
    "GitHub logins must be 1-39 letters, digits or hyphens, and not start or end with a hyphen",
    |value: &str| {
        (1..=39).contains(&value.len())
            && value
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || byte == b'-')
            && !value.starts_with('-')
            && !value.ends_with('-')
    }
);

/// What a GitHub App does for piqueld, chosen before GitHub creates it.
#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum GithubAppMode {
    /// Reads the repositories it is installed on. Applications that deploy
    /// on push by polling find pushes; those waiting for the webhook don't.
    Repositories,
    /// Reads them, and reports each push to the webhook hostname, so
    /// applications deploying on push with `webhook` deploy within seconds.
    /// Needs a webhook hostname.
    Push,
}

/// Starts connecting a GitHub App: who will own it, what it does, and where
/// GitHub sends the browser back to.
#[derive(Clone, Debug, Default, Deserialize, Serialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct GithubAppStart {
    /// The organization to create the app in; absent, the account signed in
    /// to GitHub in the browser owns it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub organization: Option<GithubLogin>,
    /// What the app does. `push` fails with `github_webhook_hostname_missing`
    /// while piqueld has no webhook hostname. Absent, the app reports pushes
    /// exactly when piqueld has one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mode: Option<GithubAppMode>,
    /// A port of `127.0.0.1` on the browser's machine that GitHub sends the
    /// browser back to, at [`Self::LOOPBACK_PATH`], instead of the
    /// dashboard's settings page: how `piquelctl github connect` receives
    /// the [`GithubAppCode`].
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schema(value_type = Option<u16>, minimum = 1)]
    pub loopback_port: Option<NonZeroU16>,
}

impl GithubAppStart {
    /// The path GitHub sends the browser back to on the loopback port.
    pub const LOOPBACK_PATH: &str = "/callback";

    /// Where GitHub sends the browser back to with the code: the loopback
    /// port, when there is one, else `settings`, the dashboard's settings
    /// page.
    #[must_use]
    pub fn redirect_url(&self, settings: &str) -> String {
        match self.loopback_port {
            Some(port) => format!("http://127.0.0.1:{port}{}", Self::LOOPBACK_PATH),
            None => settings.to_owned(),
        }
    }
}

/// The form that creates the app on GitHub: a browser posts `manifest`, as
/// the form field of that name, to `url`. GitHub then sends the browser back
/// to the dashboard's settings page, or the loopback port, with the
/// [`GithubAppCode`] that finishes connecting it.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize, ToSchema)]
pub struct GithubAppForm {
    /// GitHub's page creating an app, with the flow's `state`.
    pub url: String,
    /// The app's settings, as GitHub's app manifest JSON.
    pub manifest: String,
}

/// Finishes connecting the GitHub App: the query parameters GitHub sent the
/// browser back with.
#[derive(Clone, Deserialize, Serialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct GithubAppCode {
    /// The code GitHub exchanges, once and within an hour, for the app's
    /// credentials.
    pub code: String,
    /// The `state` of [`GithubAppForm::url`], tying the code to a flow this
    /// daemon started.
    pub state: String,
}

/// Hides the code, which anyone can exchange for the app's credentials.
impl std::fmt::Debug for GithubAppCode {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("GithubAppCode")
            .field("state", &self.state)
            .finish_non_exhaustive()
    }
}

/// The connected GitHub App. Its private key and webhook secret are never
/// returned.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize, ToSchema)]
pub struct GithubApp {
    /// GitHub's ID of the app.
    pub id: i64,
    /// The app's name in its URLs, as in `https://github.com/apps/<slug>`.
    pub slug: String,
    /// The app's display name.
    pub name: String,
    /// The account or organization owning it.
    pub owner: GithubLogin,
    /// Whether `owner` is an organization.
    pub organization: bool,
    /// Whether piqueld holds the secret of the app's webhook, so it accepts
    /// the pushes GitHub reports: the app was created to report them, or its
    /// webhook was turned on later.
    pub webhook: bool,
    /// When it was connected, in Unix milliseconds.
    pub connected_at_ms: i64,
}

impl GithubApp {
    /// The app's public page on GitHub.
    #[must_use]
    pub fn page_url(&self) -> String {
        format!("{GITHUB_URL}/apps/{}", self.slug)
    }

    /// GitHub's page installing the app on an account's repositories, or
    /// changing which ones it reads.
    #[must_use]
    pub fn install_url(&self) -> String {
        format!("{}/installations/new", self.page_url())
    }

    /// The app's settings on GitHub, where its owner can delete it.
    #[must_use]
    pub fn settings_url(&self) -> String {
        if self.organization {
            format!(
                "{GITHUB_URL}/organizations/{}/settings/apps/{}",
                self.owner, self.slug
            )
        } else {
            format!("{GITHUB_URL}/settings/apps/{}", self.slug)
        }
    }
}

/// The daemon's GitHub connection, and what its push delivery needs.
#[derive(Clone, Debug, Default, Deserialize, Eq, PartialEq, Serialize, ToSchema)]
pub struct GithubStatus {
    /// The connected app; absent until one is.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub app: Option<GithubApp>,
    /// The URL GitHub delivers pushes to, on the webhook hostname; absent
    /// while piqueld has none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub webhook_url: Option<String>,
    /// How public traffic reaches piqueld now, which decides what forwards
    /// deliveries to it; absent from older daemons, which report no more
    /// than whether the app has a webhook.
    #[serde(default)]
    pub public_traffic: Option<PublicTraffic>,
    /// When piqueld last accepted a delivery signed with the app's webhook
    /// secret, in Unix milliseconds; absent when none arrived since piqueld
    /// started or the webhook last changed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_delivery_ms: Option<i64>,
    /// Where the app comes from: `configured` while the daemon's
    /// configuration file sets it, which only the file changes.
    #[serde(default)]
    pub source: SettingSource,
    /// Whether an app connected through the API is kept, unused, while the
    /// configuration file sets another. It is used again once the file no
    /// longer sets one, and disconnecting deletes it.
    #[serde(default)]
    pub overrides_stored: bool,
}

impl GithubStatus {
    /// What delivers webhooks to [`Self::webhook_url`] now, as
    /// [`PublicTraffic::webhook_delivery`] says; `None` without one.
    #[must_use]
    pub fn webhook_readiness(&self) -> Option<&'static str> {
        self.webhook_url.as_ref()?;
        Some(self.public_traffic?.webhook_delivery())
    }

    /// How far the connected app's push delivery got; `None` without an
    /// app, or from an older daemon, which doesn't say.
    #[must_use]
    pub fn push(&self) -> Option<GithubPush> {
        let app = self.app.as_ref()?;
        self.public_traffic?;
        Some(
            match (app.webhook, &self.webhook_url, self.last_delivery_ms) {
                (false, _, _) => GithubPush::Off,
                (true, None, _) => GithubPush::NoHostname,
                (true, Some(_), None) => GithubPush::Waiting,
                (true, Some(_), Some(at_ms)) => GithubPush::Receiving(at_ms),
            },
        )
    }

    /// The installation check of the GitHub App, from piqueld's side and,
    /// once asked, GitHub's `check`: unconfigured without an app, degraded
    /// by a failure either side knows, pending until a delivery confirms
    /// push delivery, and ready when it did or the app gives repository
    /// access only.
    #[must_use]
    pub fn readiness(&self, check: Option<&GithubCheck>) -> SystemCheck {
        let verdict =
            |state, message: String| SystemCheck::new(SystemCheckId::GithubApp, state, message);
        let Some(app) = &self.app else {
            return verdict(
                CheckState::Unconfigured,
                "no GitHub App is connected, so piqueld reads private GitHub repositories only over SSH".to_owned(),
            )
            .next_step(
                "Connect one with `piquelctl github connect`, or on the GitHub card in Settings.",
            );
        };
        if let Some(problem) = check.and_then(|check| self.problem(app, check)) {
            return problem;
        }
        let push = self.push().unwrap_or(GithubPush::Off);
        let found = format!("{}: {}", app.name, push.summary());
        match push {
            GithubPush::Off | GithubPush::Receiving(_) => verdict(CheckState::Ready, found),
            GithubPush::NoHostname => verdict(CheckState::Degraded, found)
                .next_step(if self.source == SettingSource::Configured {
                    "Set a webhook hostname with `piquelctl addresses set-webhook`, or remove `github.app.webhook_secret_file` and restart piqueld."
                } else {
                    "Set a webhook hostname with `piquelctl addresses set-webhook`, or turn push delivery off with `piquelctl github webhook disable`."
                })
                .action(CheckAction::configure("ingress.webhook_hostname")),
            GithubPush::Waiting
                if check
                    .and_then(|check| check.delivery_to(self))
                    .is_some_and(GithubDelivery::accepted) =>
            {
                verdict(
                    CheckState::Ready,
                    format!("{}: piqueld accepted GitHub's latest delivery.", app.name),
                )
            }
            GithubPush::Waiting => verdict(CheckState::Pending, found)
                .next_step("Run `piquelctl github check` to see what GitHub reports.")
                .action(CheckAction::command("piquelctl github check")),
        }
    }

    /// What `check` says keeps `app` from reading repositories, or from
    /// delivering its pushes to the webhook hostname; `None` when nothing.
    fn problem(&self, app: &GithubApp, check: &GithubCheck) -> Option<SystemCheck> {
        let degraded = |message: String, next: String| {
            Some(
                SystemCheck::new(
                    SystemCheckId::GithubApp,
                    CheckState::Degraded,
                    format!("{}: {message}", app.name),
                )
                .next_step(next),
            )
        };
        if check.installations.is_empty() {
            return degraded(
                "it isn't installed on any account, so it reads no private repository".to_owned(),
                format!("Choose its repositories at {}.", app.install_url()),
            );
        }
        if check.installations.iter().all(|on| on.suspended) {
            return degraded(
                "every account it is installed on suspended it, so it reads no private repository"
                    .to_owned(),
                "Unsuspend it under GitHub Apps in the account's settings on GitHub.".to_owned(),
            );
        }
        let expected = self.webhook_url.as_ref().filter(|_| app.webhook)?;
        if !check.webhook_matches(self) {
            let found = if check.webhook_url.is_some() {
                format!("GitHub delivers its pushes to another URL than {expected}")
            } else {
                "GitHub has no webhook URL for it".to_owned()
            };
            return if self.source == SettingSource::Configured {
                degraded(
                    found,
                    format!(
                        "Set the webhook URL to {expected} at {}.",
                        app.settings_url()
                    ),
                )
            } else {
                degraded(
                    found,
                    "Select Update webhook on the GitHub card, or run `piquelctl github webhook enable`.".to_owned(),
                )
                .map(|check| {
                    check.action(CheckAction::command("piquelctl github webhook enable"))
                })
            };
        }
        if let Some(delivery) = &check.latest_delivery
            && let Some(hint) = delivery.hint(self.source)
        {
            return degraded(delivery.failure(), format!("{hint}."));
        }
        let unsubscribed: Vec<_> = check
            .installations
            .iter()
            .filter(|on| !on.push && !on.suspended)
            .map(|on| on.account.as_str())
            .collect();
        if unsubscribed.is_empty() {
            return None;
        }
        degraded(
            format!("GitHub sends no push events to {}", unsubscribed.join(", ")),
            format!(
                "Select Active under Webhook and Push under Subscribe to events at {}.",
                app.settings_url()
            ),
        )
    }
}

/// How far the connected GitHub App's push delivery got, from piqueld's
/// side. [`GithubCheck`] adds GitHub's.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum GithubPush {
    /// The app gives repository access only: piqueld holds no webhook
    /// secret, so it accepts none of its deliveries.
    Off,
    /// piqueld holds the secret, but has no webhook hostname to receive
    /// deliveries on.
    NoHostname,
    /// Ready to receive, but no delivery arrived since piqueld started or
    /// the webhook last changed.
    Waiting,
    /// piqueld accepted a delivery at this time, in Unix milliseconds.
    Receiving(i64),
}

impl GithubPush {
    /// The state as a sentence for the CLI and the dashboard, which add
    /// their own next step.
    #[must_use]
    pub const fn summary(self) -> &'static str {
        match self {
            Self::Off => {
                "Off: the app gives repository access only. Applications that deploy on push by polling still find pushes; those waiting for the webhook don't."
            }
            Self::NoHostname => {
                "Not received: piqueld has no webhook hostname, so nothing receives the app's deliveries."
            }
            Self::Waiting => {
                "Waiting: no delivery arrived since piqueld started or the webhook changed. Push to a repository the app is installed on."
            }
            Self::Receiving(_) => "Receiving: piqueld accepted a signed delivery.",
        }
    }
}

/// What GitHub says about the connected app, read live with its key:
/// where it is installed, its webhook's URL, and its latest delivery.
#[derive(Clone, Debug, Default, Deserialize, Eq, PartialEq, Serialize, ToSchema)]
pub struct GithubCheck {
    /// The app verified against `[github.app]`. Absent for saved apps.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub configured_app: Option<GithubApp>,
    /// The accounts the app is installed on, each choosing the repositories
    /// it reads; empty until it is installed.
    pub installations: Vec<GithubInstallation>,
    /// The URL the app's webhook delivers to, as set on GitHub; absent when
    /// none is set.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub webhook_url: Option<String>,
    /// GitHub's latest attempt at delivering to the webhook; absent when it
    /// lists none since piqueld last changed the webhook.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub latest_delivery: Option<GithubDelivery>,
}

impl GithubCheck {
    /// Returns this check if it verified the configured app in `status`.
    ///
    /// # Errors
    /// The app changed between reading its status and checking it.
    pub fn for_status(self, status: &GithubStatus) -> Result<Self, &'static str> {
        let configured = status
            .app
            .as_ref()
            .filter(|_| status.source == SettingSource::Configured);
        if self.configured_app.as_ref() != configured {
            return Err(
                "The GitHub App changed during the check. Refresh its status and check again.",
            );
        }
        Ok(self)
    }

    /// Whether the app's webhook on GitHub delivers to `status`'s webhook
    /// URL; `false` while piqueld has none.
    #[must_use]
    pub fn webhook_matches(&self, status: &GithubStatus) -> bool {
        status.webhook_url.is_some() && self.webhook_url == status.webhook_url
    }

    /// Leaves out the latest delivery when GitHub made it up to `until_ms`,
    /// in Unix milliseconds, or in the same second when GitHub gives no finer
    /// time.
    pub fn forget_delivery_until(&mut self, until_ms: i64) {
        let until = UtcTime(until_ms).rfc3339();
        self.latest_delivery
            .take_if(|delivery| delivery.delivered_at.trim_end_matches('Z') <= until.as_str());
    }

    /// GitHub's latest delivery, when `status`'s app receives pushes and its
    /// webhook delivers to `status`'s webhook URL.
    #[must_use]
    pub fn delivery_to(&self, status: &GithubStatus) -> Option<&GithubDelivery> {
        self.latest_delivery
            .as_ref()
            .filter(|_| status.app.as_ref().is_some_and(|app| app.webhook))
            .filter(|_| self.webhook_matches(status))
    }
}

/// An account the GitHub App is installed on.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize, ToSchema)]
pub struct GithubInstallation {
    /// The account's login.
    pub account: String,
    /// Whether the app reads all of its repositories, rather than selected
    /// ones.
    pub all_repositories: bool,
    /// Whether the installation receives `push` events, which needs the app
    /// subscribed to them.
    pub push: bool,
    /// Whether the account suspended the app.
    pub suspended: bool,
}

/// One of GitHub's attempts at delivering to the app's webhook.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize, ToSchema)]
pub struct GithubDelivery {
    /// When GitHub delivered it, as GitHub's RFC 3339 time.
    pub delivered_at: String,
    /// Its event, such as `push` or `ping`.
    pub event: String,
    /// The HTTP status it was answered with, `204` from piqueld; `0` when
    /// GitHub got no answer.
    pub status_code: u16,
    /// GitHub's description of the result, such as `OK` or `Invalid HTTP
    /// Response: 404`.
    pub status: String,
}

impl GithubDelivery {
    /// Whether it was answered with a success status, by piqueld or another
    /// server.
    #[must_use]
    pub const fn succeeded(&self) -> bool {
        matches!(self.status_code, 200..=299)
    }

    /// Whether piqueld's receiver took it, which it answers with `204`.
    #[must_use]
    pub const fn accepted(&self) -> bool {
        self.status_code == 204
    }

    /// Whether it failed before piqueld's receiver answered: GitHub got no
    /// answer, or one piqueld never sends.
    #[must_use]
    pub const fn lost(&self) -> bool {
        !self.succeeded() && !matches!(self.status_code, 401 | 408 | 413 | 503)
    }

    /// The failed delivery as a clause, without a final full stop.
    #[must_use]
    pub fn failure(&self) -> String {
        format!(
            "GitHub couldn't deliver {} at {}: {} {}",
            self.event, self.delivered_at, self.status_code, self.status
        )
    }

    /// What to check after a failed delivery for an app from `source`,
    /// without a final full stop. Returns `None` on success.
    #[must_use]
    pub fn hint(&self, source: SettingSource) -> Option<&'static str> {
        Some(match self.status_code {
            200..=299 => return None,
            _ if self.status_code == 0 || self.status.contains("failed to connect") => {
                "GitHub got no answer: check the webhook hostname's DNS record and what serves it, with `piquelctl addresses status`"
            }
            401 if source == SettingSource::Configured => {
                "piqueld refused the signature. Check that the app's webhook secret matches github.app.webhook_secret_file and restart piqueld after changing the file"
            }
            401 => {
                "piqueld refused its signature: push delivery is off in piqueld, GitHub holds another secret, or another app sent it. To give GitHub piqueld's secret, select Update webhook, or Turn on push delivery while it is off, on the GitHub card, or run `piquelctl github webhook enable`"
            }
            408 | 413 | 503 => "piqueld answered but couldn't take it: see its logs",
            _ => {
                "Something other than piqueld's receiver answered, such as a proxy or a server at an old address: compare the webhook URL with piqueld's"
            }
        })
    }
}

/// The connected app once its webhook changed.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize, ToSchema)]
pub struct GithubWebhookChange {
    /// The app.
    pub app: GithubApp,
    /// Whether the app's webhook may still need turning on in its settings
    /// on GitHub: **Active**, and the **Push** event, which GitHub's API
    /// can't change. `false` only when piqueld held a webhook secret before,
    /// every installation receives push events, and GitHub's latest delivery
    /// was a push piqueld accepted.
    pub activate: bool,
}

/// A repository on `github.com` named by its HTTPS URL.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct GithubRepository<'a> {
    /// The account or organization owning it.
    pub owner: &'a str,
    /// Its repository name.
    pub name: &'a str,
}

impl<'a> GithubRepository<'a> {
    /// The repository `url` names when it is `https://github.com/<owner>/<name>`,
    /// with an optional `.git` suffix or trailing slash.
    #[must_use]
    pub fn parse(url: &'a str) -> Option<Self> {
        let path = url.strip_prefix(GITHUB_URL)?.strip_prefix('/')?;
        let path = path.strip_suffix('/').unwrap_or(path);
        let path = path.strip_suffix(".git").unwrap_or(path);
        let (owner, name) = path.split_once('/')?;
        let valid_name = !name.is_empty()
            && !matches!(name, "." | "..")
            && name
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || b"-_.".contains(&byte));
        (GithubLogin::parse(owner).is_ok() && valid_name).then_some(Self { owner, name })
    }

    /// Its `owner/name` key in lower case: GitHub's names ignore case.
    #[must_use]
    pub fn key(&self) -> String {
        format!("{}/{}", self.owner, self.name).to_ascii_lowercase()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// GitHub's answer turns a locally ready app into a failure it can see,
    /// and confirms push delivery only with piqueld's own 204 at piqueld's
    /// webhook URL. An app for repository access alone ignores the webhook.
    #[test]
    fn readiness_follows_what_github_reports() {
        let url = "https://hooks.example.com/hooks/github";
        let check = |webhook_url: &str, status_code| GithubCheck {
            installations: vec![GithubInstallation {
                account: "example".into(),
                all_repositories: true,
                push: true,
                suspended: false,
            }],
            webhook_url: Some(webhook_url.into()),
            latest_delivery: Some(GithubDelivery {
                delivered_at: "2026-12-15T10:00:00Z".into(),
                event: "push".into(),
                status_code,
                status: "answered".into(),
            }),
            ..GithubCheck::default()
        };
        let uninstalled = GithubCheck::default();
        let elsewhere = check("https://old.example.com/hooks/github", 204);
        for (webhook, check, state) in [
            (false, None, CheckState::Ready),
            (false, Some(&check(url, 502)), CheckState::Ready),
            (false, Some(&uninstalled), CheckState::Degraded),
            (true, None, CheckState::Pending),
            (true, Some(&check(url, 204)), CheckState::Ready),
            (true, Some(&check(url, 200)), CheckState::Pending),
            (true, Some(&check(url, 401)), CheckState::Degraded),
            (true, Some(&elsewhere), CheckState::Degraded),
        ] {
            let status = GithubStatus {
                app: Some(GithubApp {
                    id: 7,
                    slug: "piqueld-test".into(),
                    name: "piqueld-test".into(),
                    owner: GithubLogin::parse("example").expect("the login parses"),
                    organization: false,
                    webhook,
                    connected_at_ms: 0,
                }),
                webhook_url: Some(url.into()),
                public_traffic: Some(PublicTraffic::Direct),
                ..GithubStatus::default()
            };
            let found = status.readiness(check);
            assert_eq!(found.state, Some(state), "{webhook} {check:?}: {found:?}");
        }
    }
}

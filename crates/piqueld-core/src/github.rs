//! The GitHub App piqueld reads private repositories and receives pushes
//! through: starting and finishing GitHub's app manifest flow, which creates
//! it, and the app once connected.
use crate::names::validated_string;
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

/// Starts connecting a GitHub App: who will own it, and where GitHub sends
/// the browser back to.
#[derive(Clone, Debug, Default, Deserialize, Serialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct GithubAppStart {
    /// The organization to create the app in; absent, the account signed in
    /// to GitHub in the browser owns it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub organization: Option<GithubLogin>,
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
    /// Whether GitHub reports pushes to the daemon's webhook hostname, which
    /// it does when the daemon had one as the app was created.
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

/// The daemon's GitHub connection.
#[derive(Clone, Debug, Default, Deserialize, Eq, PartialEq, Serialize, ToSchema)]
pub struct GithubStatus {
    /// The connected app; absent until one is.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub app: Option<GithubApp>,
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

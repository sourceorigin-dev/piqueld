//! GitHub, through the daemon's GitHub App: creating the app with GitHub's
//! app manifest flow, in which a browser posts the app's settings to GitHub
//! and GitHub hands back a code the daemon exchanges for its credentials.

use piqueld_core::github::{GITHUB_URL, GithubAppCode, GithubAppForm, GithubAppStart, GithubLogin};
use piqueld_store::NewGithubApp;
use serde::Deserialize;
use std::time::{Duration, Instant};
use zeroize::Zeroizing;

/// GitHub's REST API.
const API_URL: &str = "https://api.github.com";
/// The REST API version requests ask for.
const API_VERSION: &str = "2022-11-28";
/// Longest a request to GitHub may take: less than the API client waits for
/// the daemon, so it receives the daemon's error.
const TIMEOUT: Duration = Duration::from_secs(20);
/// How long a started flow can be finished: as long as GitHub's code lives.
const FLOW_LIFETIME: Duration = Duration::from_hours(1);
/// Most flows waiting to be finished at once; starting another forgets the
/// oldest.
const FLOWS: usize = 16;
/// The dashboard page GitHub sends the browser back to, from the daemon's
/// public URL.
const SETTINGS_PATH: &str = "/dashboard/settings";
/// Path of the app's webhook deliveries, on the webhook hostname.
pub const WEBHOOK_PATH: &str = "/hooks/github";

/// Why connecting the GitHub App failed.
#[derive(Debug, thiserror::Error)]
pub enum GithubError {
    /// The code's `state` names no flow this daemon started within the last
    /// hour, or one already finished.
    #[error("this GitHub App connection was not started by this daemon, or it expired")]
    UnknownFlow,
    /// The code isn't one GitHub hands out.
    #[error("the code is not a GitHub app manifest code")]
    InvalidCode,
    /// No random state could be generated.
    #[error("could not generate a random state")]
    Random(#[source] getrandom::Error),
    /// GitHub couldn't be reached, or its response couldn't be read. The
    /// error has no URL, which may hold a code.
    #[error("GitHub could not be reached")]
    Unreachable(#[source] reqwest::Error),
    /// GitHub refused the request.
    #[error("GitHub answered {status}: {message}")]
    Refused {
        /// Its HTTP status.
        status: reqwest::StatusCode,
        /// The message of its JSON error body.
        message: String,
    },
}

/// A manifest flow started and not yet finished.
struct Flow {
    /// Random state tying GitHub's callback to this flow.
    state: String,
    /// Whether the manifest included a webhook URL.
    webhook: bool,
    /// When the flow expires.
    expires: Instant,
}

/// The daemon's side of GitHub: the API client and the manifest flows
/// waiting to be finished.
pub struct Github {
    /// Sends requests to GitHub's API.
    client: reqwest::Client,
    /// GitHub's API, [`API_URL`] outside tests.
    api_url: String,
    /// Each flow started and not yet finished, oldest first.
    flows: parking_lot::Mutex<Vec<Flow>>,
}

/// What GitHub returns for a manifest code: the app it created.
#[derive(Deserialize)]
struct Conversion {
    /// GitHub's ID of the app.
    id: i64,
    /// The app's name in its URLs.
    slug: String,
    /// The app's display name.
    name: String,
    /// Who owns it.
    owner: Owner,
    /// Its PEM private key.
    pem: Zeroizing<String>,
    /// The secret its webhook deliveries are signed with.
    #[serde(default)]
    webhook_secret: Option<Zeroizing<String>>,
}

/// The account owning an app.
#[derive(Deserialize)]
struct Owner {
    /// Its login.
    login: GithubLogin,
    /// What kind of account it is.
    #[serde(rename = "type")]
    kind: OwnerKind,
}

/// The kinds of account that own apps.
#[derive(Deserialize, PartialEq, Eq)]
enum OwnerKind {
    /// An organization.
    Organization,
    /// A personal account, or any other kind.
    #[serde(other)]
    User,
}

/// GitHub's error body.
#[derive(Deserialize)]
struct Failure {
    /// What went wrong.
    message: String,
}

impl Github {
    /// A client for GitHub's API.
    ///
    /// # Errors
    /// Returns the HTTP client's initialization error.
    pub fn new() -> Result<Self, reqwest::Error> {
        Ok(Self::with_api(
            reqwest::Client::builder()
                .timeout(TIMEOUT)
                .redirect(reqwest::redirect::Policy::none())
                .user_agent(format!("piqueld/{}", piqueld_core::version::NUMBER))
                .build()?,
            API_URL.into(),
        ))
    }

    /// A client for the API at `api_url`, such as a fake one in tests.
    pub(crate) fn with_api(client: reqwest::Client, api_url: String) -> Self {
        Self {
            client,
            api_url,
            flows: parking_lot::Mutex::default(),
        }
    }

    /// Starts a manifest flow creating the app `start` asks for, which
    /// returns to the dashboard at `public_url` and, given `webhook_url`,
    /// reports pushes there. Returns the form a browser posts to GitHub.
    ///
    /// # Errors
    /// [`GithubError::Random`] when no state can be generated.
    pub fn start(
        &self,
        start: &GithubAppStart,
        public_url: &str,
        webhook_url: Option<&str>,
    ) -> Result<GithubAppForm, GithubError> {
        let mut random = [0_u8; 16];
        getrandom::fill(&mut random).map_err(GithubError::Random)?;
        let state = hex::encode(random);
        let settings = format!("{public_url}{SETTINGS_PATH}");
        let mut manifest = serde_json::json!({
            "name": format!("piqueld-{}", &state[..8]),
            "url": public_url,
            "redirect_url": start.redirect_url(&settings),
            "setup_url": settings,
            "setup_on_update": true,
            "public": false,
            "default_permissions": { "contents": "read", "metadata": "read" },
        });
        if let Some(url) = webhook_url {
            manifest["hook_attributes"] = serde_json::json!({ "url": url, "active": true });
            manifest["default_events"] = serde_json::json!(["push"]);
        }
        let url = match &start.organization {
            Some(organization) => {
                format!("{GITHUB_URL}/organizations/{organization}/settings/apps/new?state={state}")
            }
            None => format!("{GITHUB_URL}/settings/apps/new?state={state}"),
        };
        let mut flows = self.flows.lock();
        let now = Instant::now();
        flows.retain(|flow| flow.expires > now);
        if flows.len() >= FLOWS {
            flows.remove(0);
        }
        flows.push(Flow {
            state,
            webhook: webhook_url.is_some(),
            expires: now + FLOW_LIFETIME,
        });
        Ok(GithubAppForm {
            url,
            manifest: manifest.to_string(),
        })
    }

    /// Finishes the flow `code` comes back from, exchanging the code for the
    /// app GitHub created and its credentials. A flow finishes once.
    ///
    /// # Errors
    /// [`GithubError::UnknownFlow`], [`GithubError::InvalidCode`], or the
    /// request's failure.
    pub async fn finish(&self, code: &GithubAppCode) -> Result<NewGithubApp, GithubError> {
        if code.code.is_empty()
            || !code
                .code
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || byte == b'_' || byte == b'-')
        {
            return Err(GithubError::InvalidCode);
        }
        let flow = {
            let mut flows = self.flows.lock();
            let now = Instant::now();
            let index = flows
                .iter()
                .position(|flow| flow.state == code.state && flow.expires > now)
                .ok_or(GithubError::UnknownFlow)?;
            flows.remove(index)
        };
        let conversion: Conversion = self
            .send(self.client.post(format!(
                "{}/app-manifests/{}/conversions",
                self.api_url, code.code
            )))
            .await?;
        Ok(NewGithubApp {
            id: conversion.id,
            slug: conversion.slug,
            name: conversion.name,
            organization: conversion.owner.kind == OwnerKind::Organization,
            owner: conversion.owner.login,
            private_key: conversion.pem,
            webhook_secret: flow
                .webhook
                .then_some(conversion.webhook_secret)
                .flatten()
                .filter(|secret| !secret.is_empty()),
        })
    }

    /// Sends `request` with GitHub's API headers and decodes its JSON body.
    async fn send<T: serde::de::DeserializeOwned>(
        &self,
        request: reqwest::RequestBuilder,
    ) -> Result<T, GithubError> {
        let response = request
            .header(reqwest::header::ACCEPT, "application/vnd.github+json")
            .header("X-GitHub-Api-Version", API_VERSION)
            .send()
            .await
            .map_err(GithubError::unreachable)?;
        let status = response.status();
        if !status.is_success() {
            let body = response.text().await.map_err(GithubError::unreachable)?;
            let message = serde_json::from_str::<Failure>(&body)
                .map_or_else(|_| "no error message".to_owned(), |failure| failure.message);
            return Err(GithubError::Refused { status, message });
        }
        response.json().await.map_err(GithubError::unreachable)
    }
}

impl GithubError {
    /// GitHub couldn't be reached, as `error` says without its URL.
    fn unreachable(error: reqwest::Error) -> Self {
        Self::Unreachable(error.without_url())
    }
}

#[cfg(test)]
mod tests;

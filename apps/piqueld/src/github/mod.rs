//! GitHub, through the daemon's GitHub App: creating the app with GitHub's
//! app manifest flow, in which a browser posts the app's settings to GitHub
//! and GitHub hands back a code the daemon exchanges for its credentials,
//! reading the repositories it is installed on with installation tokens,
//! and checking and pointing its webhook as the app itself.

pub(crate) mod webhook;

use base64::Engine as _;
use piqueld_core::ErrorChain as _;
use piqueld_core::github::{
    GITHUB_URL, GithubApp, GithubAppCode, GithubAppForm, GithubAppStart, GithubCheck,
    GithubDelivery, GithubInstallation, GithubLogin,
};
use piqueld_store::{GithubAppKey, NewGithubApp, Store, StoreError};
use serde::Deserialize;
use std::collections::HashMap;
use std::sync::Arc;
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
/// How long an installation token is used: GitHub's tokens last an hour.
const TOKEN_LIFETIME: Duration = Duration::from_mins(50);
/// How long a repository the app isn't installed on is read anonymously
/// before the app is asked again.
const UNINSTALLED_LIFETIME: Duration = Duration::from_mins(1);
/// Installations GitHub lists a page, its most.
const INSTALLATIONS_PAGE: usize = 100;
/// How long the app's signed requests are valid; GitHub accepts at most 10
/// minutes.
const JWT_LIFETIME_SECONDS: i64 = 540;
/// The Git configuration key whose value Git sends with every request to
/// github.com.
const EXTRA_HEADER: &str = "http.https://github.com/.extraHeader";
pub use piqueld_core::github::WEBHOOK_PATH;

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
    /// The key in `[github.app]` that differs from the authenticated app.
    #[error(
        "github.app.{0} doesn't match the authenticated GitHub App. Correct it and restart piqueld"
    )]
    AppMismatch(&'static str),
    /// GitHub didn't identify the authenticated app's owner.
    #[error(
        "GitHub returned no owner for the authenticated app, so piqueld can't verify github.app.owner"
    )]
    MissingOwner,
    /// The app's private key could not sign a request.
    #[error("sign a request with the GitHub App's private key")]
    Sign(#[source] openssl::error::ErrorStack),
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

/// What a Git command reaching a repository authenticates with: the app's
/// installation token for a github.com repository it is installed on, or
/// nothing.
#[derive(Default)]
pub(crate) struct GitAccess {
    /// The `Authorization` header Git sends to github.com.
    authorization: Option<Zeroizing<String>>,
}

impl GitAccess {
    /// Has `command`, a Git command, send the token to github.com through
    /// its environment, never its arguments.
    pub(crate) fn apply(&self, command: &mut tokio::process::Command) {
        if let Some(authorization) = &self.authorization {
            command
                .env("GIT_CONFIG_COUNT", "1")
                .env("GIT_CONFIG_KEY_0", EXTRA_HEADER)
                .env("GIT_CONFIG_VALUE_0", authorization.as_str());
        }
    }
}

pub(crate) use piqueld_core::github::GithubRepository as Repository;

/// The installation token the app last got for a repository.
struct Grant {
    /// The app it was got with.
    app: i64,
    /// The token, absent when the app isn't installed on the repository.
    token: Option<Zeroizing<String>>,
    /// When it stops being used.
    expires: Instant,
}

/// The daemon's side of GitHub: the API client, the manifest flows waiting
/// to be finished, and the installation tokens Git reads repositories with.
pub struct Github {
    /// Sends requests to GitHub's API.
    client: reqwest::Client,
    /// GitHub's API, [`API_URL`] outside tests.
    api_url: String,
    /// Holds the connected app's private key.
    store: Arc<Store>,
    /// Each flow started and not yet finished, oldest first.
    flows: parking_lot::Mutex<Vec<Flow>>,
    /// The last grant of each repository, by [`Repository::key`].
    grants: parking_lot::Mutex<HashMap<String, Grant>>,
    /// The app the configuration file sets, which takes the place of the
    /// stored one; set once, at startup.
    configured: std::sync::OnceLock<Configured>,
}

/// The app the configuration file sets, and when the daemon started using
/// it.
struct Configured {
    /// The file's `[github.app]`.
    app: piqueld_config::GithubAppConfig,
    /// When the daemon read it, in Unix milliseconds.
    since_ms: i64,
}

/// The app's installation on a repository.
#[derive(Deserialize)]
struct Installation {
    /// GitHub's ID of the installation.
    id: i64,
}

/// An installation token GitHub issued.
#[derive(Deserialize)]
struct AccessToken {
    /// The token.
    token: Zeroizing<String>,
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

/// The app GitHub authenticated, for checking the configured links.
#[derive(Deserialize)]
struct AuthenticatedApp {
    /// GitHub's ID of the app.
    id: i64,
    /// The app's name in its URLs.
    slug: String,
    /// The account that owns it, if GitHub reports one.
    owner: Option<Owner>,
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

/// An installation of the app, as GitHub lists it.
#[derive(Deserialize)]
struct ListedInstallation {
    /// The account it is installed on; absent for an enterprise.
    #[serde(default)]
    account: Option<Account>,
    /// `all` or `selected`.
    repository_selection: String,
    /// The events it receives.
    #[serde(default)]
    events: Vec<String>,
    /// When the account suspended the app, if it did.
    #[serde(default)]
    suspended_at: Option<String>,
}

/// An account an installation belongs to.
#[derive(Deserialize)]
struct Account {
    /// Its login.
    login: String,
}

/// The app's webhook configuration on GitHub.
#[derive(Deserialize)]
struct HookConfig {
    /// Where it delivers; empty or absent when unset.
    #[serde(default)]
    url: Option<String>,
}

/// GitHub's error body.
#[derive(Deserialize)]
struct Failure {
    /// What went wrong.
    message: String,
}

impl Github {
    /// A client for GitHub's API, as the app connected in `store`.
    ///
    /// # Errors
    /// Returns the HTTP client's initialization error.
    pub fn new(store: Arc<Store>) -> Result<Self, reqwest::Error> {
        Ok(Self::with_api(
            reqwest::Client::builder()
                .timeout(TIMEOUT)
                .redirect(reqwest::redirect::Policy::none())
                .user_agent(format!("piqueld/{}", piqueld_core::version::NUMBER))
                .build()?,
            API_URL.into(),
            store,
        ))
    }

    /// A client for the API at `api_url`, such as a fake one in tests.
    pub(crate) fn with_api(client: reqwest::Client, api_url: String, store: Arc<Store>) -> Self {
        Self {
            client,
            api_url,
            store,
            flows: parking_lot::Mutex::default(),
            grants: parking_lot::Mutex::default(),
            configured: std::sync::OnceLock::new(),
        }
    }

    /// Uses `app`, the configuration file's `[github.app]`, in place of the
    /// stored app. Only the first call takes effect.
    pub(crate) fn configure(&self, app: piqueld_config::GithubAppConfig) {
        let since_ms = piqueld_store::now_ms();
        drop(self.configured.set(Configured { app, since_ms }));
    }

    /// The public settings of the app pinned at startup, if any.
    pub(crate) fn configured_app(&self) -> Option<GithubApp> {
        let Configured { app, since_ms } = self.configured.get()?;
        Some(GithubApp {
            id: app.id,
            slug: app.slug.clone(),
            name: app.slug.clone(),
            owner: app.owner.clone(),
            organization: app.organization,
            webhook: app.webhook_secret.is_some(),
            connected_at_ms: *since_ms,
        })
    }

    /// The private key of the app in use.
    ///
    /// # Errors
    /// Returns secret storage or database errors.
    pub(crate) async fn key(&self) -> Result<Option<GithubAppKey>, StoreError> {
        let Some(Configured { app, .. }) = self.configured.get() else {
            return self.store.github_app_key().await;
        };
        Ok(Some(GithubAppKey {
            id: app.id,
            private_key: Zeroizing::new(app.private_key.expose().as_bytes().to_vec()),
        }))
    }

    /// The webhook secret of the app in use, if it receives pushes.
    ///
    /// # Errors
    /// Returns secret storage or database errors.
    pub(crate) async fn webhook_secret(&self) -> Result<Option<Zeroizing<Vec<u8>>>, StoreError> {
        let Some(Configured { app, .. }) = self.configured.get() else {
            return self.store.github_webhook_secret().await;
        };
        Ok((app.webhook_secret.as_ref())
            .map(|secret| Zeroizing::new(secret.expose().as_bytes().to_vec())))
    }

    /// What a Git command reaching `url` authenticates with: an installation
    /// token when `url` is a github.com repository the connected app is
    /// installed on, else nothing, so other repositories, every repository
    /// while no app is connected, and public repositories during key or GitHub
    /// failures are read anonymously. Tokens are reused for [`TOKEN_LIFETIME`].
    pub(crate) async fn access(&self, url: &str) -> GitAccess {
        let Some(repository) = Repository::parse(url) else {
            return GitAccess::default();
        };
        let key = match self.key().await {
            Ok(Some(key)) => key,
            Ok(None) => return GitAccess::default(),
            Err(error) => {
                tracing::warn!(
                    error = %error.chain_line(),
                    repository = %repository.key(),
                    "failed to read GitHub App private key; reading anonymously"
                );
                return GitAccess::default();
            }
        };
        let name = repository.key();
        let now = Instant::now();
        let cached = self
            .grants
            .lock()
            .get(&name)
            .filter(|grant| grant.app == key.id && grant.expires > now)
            .map(|grant| grant.token.clone());
        let token = if let Some(token) = cached {
            token
        } else {
            let token = match self.token(&key, &repository).await {
                Ok(token) => token,
                Err(error) => {
                    tracing::warn!(
                        error = %error.chain_line(),
                        repository = %name,
                        "failed to get GitHub App installation token; reading anonymously"
                    );
                    None
                }
            };
            let lifetime = match token {
                Some(_) => TOKEN_LIFETIME,
                None => UNINSTALLED_LIFETIME,
            };
            let mut grants = self.grants.lock();
            grants.retain(|_, grant| grant.expires > now);
            grants.insert(
                name,
                Grant {
                    app: key.id,
                    token: token.clone(),
                    expires: now + lifetime,
                },
            );
            token
        };
        GitAccess {
            authorization: token.map(|token| {
                let basic = base64::engine::general_purpose::STANDARD
                    .encode(format!("x-access-token:{}", token.as_str()));
                Zeroizing::new(format!("Authorization: Basic {basic}"))
            }),
        }
    }

    /// A new installation token reading only `repository`, or none when the
    /// app isn't installed on it, or GitHub moved it, which Git then reads
    /// at its new address anonymously.
    async fn token(
        &self,
        key: &GithubAppKey,
        repository: &Repository<'_>,
    ) -> Result<Option<Zeroizing<String>>, GithubError> {
        let jwt = Self::jwt(key)?;
        let installation = self
            .send::<Installation>(
                self.client
                    .get(format!(
                        "{}/repos/{}/{}/installation",
                        self.api_url, repository.owner, repository.name
                    ))
                    .bearer_auth(jwt.as_str()),
            )
            .await;
        let installation = match installation {
            Err(GithubError::Refused { status, .. })
                if status == reqwest::StatusCode::NOT_FOUND || status.is_redirection() =>
            {
                return Ok(None);
            }
            installation => installation?,
        };
        let token: AccessToken = self
            .send(
                self.client
                    .post(format!(
                        "{}/app/installations/{}/access_tokens",
                        self.api_url, installation.id
                    ))
                    .bearer_auth(jwt.as_str())
                    .json(&serde_json::json!({
                        "repositories": [repository.name],
                        "permissions": Self::read_permissions(),
                    })),
            )
            .await?;
        Ok(Some(token.token))
    }

    /// A JSON Web Token that authenticates requests as the app, signed with
    /// its key.
    fn jwt(key: &GithubAppKey) -> Result<Zeroizing<String>, GithubError> {
        let encode = |bytes: &[u8]| base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(bytes);
        let now = piqueld_store::now_ms() / 1000;
        let claims = serde_json::json!({
            "iat": now - 60,
            "exp": now + JWT_LIFETIME_SECONDS,
            "iss": key.id.to_string(),
        });
        let signed = format!(
            "{}.{}",
            encode(br#"{"alg":"RS256","typ":"JWT"}"#),
            encode(claims.to_string().as_bytes())
        );
        let private_key = openssl::pkey::PKey::private_key_from_pem(&key.private_key)
            .map_err(GithubError::Sign)?;
        let signature =
            openssl::sign::Signer::new(openssl::hash::MessageDigest::sha256(), &private_key)
                .and_then(|mut signer| signer.sign_oneshot_to_vec(signed.as_bytes()))
                .map_err(GithubError::Sign)?;
        Ok(Zeroizing::new(format!("{signed}.{}", encode(&signature))))
    }

    /// The repository permissions requested for new apps and Git reads.
    fn read_permissions() -> serde_json::Value {
        serde_json::json!({ "contents": "read", "metadata": "read" })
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
            "default_permissions": Self::read_permissions(),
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

    /// What GitHub says about the app `key` signs for: its installations,
    /// its webhook's URL, and its latest delivery, read at once.
    ///
    /// # Errors
    /// [`GithubError::AppMismatch`] if the configured identity differs from
    /// GitHub's, [`GithubError::MissingOwner`] if GitHub omits its owner,
    /// [`GithubError::Sign`], or a request's failure. A webhook GitHub has
    /// no configuration or deliveries for reads as none.
    pub async fn check(&self, key: &GithubAppKey) -> Result<GithubCheck, GithubError> {
        let jwt = Self::jwt(key)?;
        let get = |path: &str| {
            self.client
                .get(format!("{}{path}", self.api_url))
                .bearer_auth(jwt.as_str())
        };
        let installations = async {
            let mut listed = Vec::new();
            for page in 1.. {
                let next = self
                    .send::<Vec<ListedInstallation>>(get(&format!(
                        "/app/installations?per_page={INSTALLATIONS_PAGE}&page={page}"
                    )))
                    .await?;
                let last = next.len() < INSTALLATIONS_PAGE;
                listed.extend(next);
                if last {
                    break;
                }
            }
            Ok::<_, GithubError>(listed)
        };
        let identity = async {
            if let Some(configured) = self.configured.get() {
                let app = &configured.app;
                let actual = self.send::<AuthenticatedApp>(get("/app")).await?;
                if actual.id != app.id {
                    return Err(GithubError::AppMismatch("id"));
                }
                if actual.slug != app.slug {
                    return Err(GithubError::AppMismatch("slug"));
                }
                let owner = actual.owner.ok_or(GithubError::MissingOwner)?;
                if !owner
                    .login
                    .as_str()
                    .eq_ignore_ascii_case(app.owner.as_str())
                {
                    return Err(GithubError::AppMismatch("owner"));
                }
                if (owner.kind == OwnerKind::Organization) != app.organization {
                    return Err(GithubError::AppMismatch("organization"));
                }
            }
            Ok(())
        };
        let (identity, installations, config, deliveries) = tokio::join!(
            identity,
            installations,
            self.send::<HookConfig>(get("/app/hook/config")),
            self.send::<Vec<GithubDelivery>>(get("/app/hook/deliveries?per_page=1")),
        );
        identity?;
        Ok(GithubCheck {
            configured_app: self.configured_app(),
            installations: installations?
                .into_iter()
                .map(|listed| GithubInstallation {
                    account: listed
                        .account
                        .map_or_else(String::new, |account| account.login),
                    all_repositories: listed.repository_selection == "all",
                    push: listed.events.iter().any(|event| event == "push"),
                    suspended: listed.suspended_at.is_some(),
                })
                .collect(),
            webhook_url: GithubError::absent_as_none(config)?
                .and_then(|config| config.url)
                .filter(|url| !url.is_empty()),
            latest_delivery: GithubError::absent_as_none(deliveries)?
                .and_then(|deliveries| deliveries.into_iter().next()),
        })
    }

    /// Points the webhook of the app `key` signs for at `url`, with a new
    /// secret, which it returns for the store. GitHub's API can't make the
    /// webhook active or subscribe it to events: its owner does that in the
    /// app's settings.
    ///
    /// # Errors
    /// [`GithubError::Random`], [`GithubError::Sign`], or the request's
    /// failure, which leaves GitHub's configuration as it was.
    pub async fn point_webhook(
        &self,
        key: &GithubAppKey,
        url: &str,
    ) -> Result<Zeroizing<String>, GithubError> {
        let mut random = Zeroizing::new([0_u8; 32]);
        getrandom::fill(random.as_mut_slice()).map_err(GithubError::Random)?;
        let secret = Zeroizing::new(hex::encode(random.as_slice()));
        let jwt = Self::jwt(key)?;
        self.respond(
            self.client
                .patch(format!("{}/app/hook/config", self.api_url))
                .bearer_auth(jwt.as_str())
                .json(&serde_json::json!({
                    "url": url,
                    "content_type": "json",
                    "insecure_ssl": "0",
                    "secret": secret.as_str(),
                })),
        )
        .await?;
        Ok(secret)
    }

    /// Sends `request` with GitHub's API headers and decodes its JSON body.
    async fn send<T: serde::de::DeserializeOwned>(
        &self,
        request: reqwest::RequestBuilder,
    ) -> Result<T, GithubError> {
        self.respond(request)
            .await?
            .json()
            .await
            .map_err(GithubError::unreachable)
    }

    /// Sends `request` with GitHub's API headers, and returns GitHub's
    /// response once its status says it succeeded.
    async fn respond(
        &self,
        request: reqwest::RequestBuilder,
    ) -> Result<reqwest::Response, GithubError> {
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
        Ok(response)
    }
}

impl GithubError {
    /// Whether the app's credentials or settings are wrong, rather than
    /// GitHub being unreachable, busy or limiting requests.
    pub(crate) fn refused(&self) -> bool {
        match self {
            Self::Refused { status, .. } => matches!(
                *status,
                reqwest::StatusCode::UNAUTHORIZED | reqwest::StatusCode::NOT_FOUND
            ),
            Self::AppMismatch(_) | Self::MissingOwner | Self::Sign(_) => true,
            Self::UnknownFlow | Self::InvalidCode | Self::Random(_) | Self::Unreachable(_) => false,
        }
    }

    /// GitHub couldn't be reached, as `error` says without its URL.
    fn unreachable(error: reqwest::Error) -> Self {
        Self::Unreachable(error.without_url())
    }

    /// `result`, with GitHub's 404 as `None`.
    fn absent_as_none<T>(result: Result<T, Self>) -> Result<Option<T>, Self> {
        match result {
            Ok(value) => Ok(Some(value)),
            Err(Self::Refused { status, .. }) if status == reqwest::StatusCode::NOT_FOUND => {
                Ok(None)
            }
            Err(error) => Err(error),
        }
    }
}

#[cfg(test)]
mod tests;

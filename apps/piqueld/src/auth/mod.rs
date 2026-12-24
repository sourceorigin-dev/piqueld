//! Passkey ceremonies, revocable credentials, and account management. What
//! each account may do is decided by its grants (see `piqueld_core::access`).
mod ceremonies;
mod management;
pub mod oauth;
mod secret;
mod sessions;
mod throttle;
use management::Bearer;
pub(crate) use secret::Secret;
pub(crate) use sessions::OPERATOR_SESSION_LIFETIME;
pub use sessions::{Credential, Identity, OAuthAccess};
pub(crate) use throttle::bucket as network;

#[cfg(test)]
mod tests;

use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
use piqueld_core::ErrorChain as _;
use piqueld_core::auth::AuthStatus;
use piqueld_core::auth::CredentialKind;
use piqueld_store::{NewCredential, now_secs};
use sha2::{Digest, Sha256};
use std::{
    collections::HashMap,
    path::{Path, PathBuf},
    sync::{Arc, OnceLock},
    time::Duration,
};
use tokio::sync::Mutex;
use webauthn_rs_core::WebauthnCore;

/// One day in seconds, the unit for credential and invitation lifetimes.
const DAY: i64 = 86_400;
/// How long a browser has to finish a WebAuthn ceremony.
const WEBAUTHN_TIMEOUT: Duration = Duration::from_mins(5);
/// Seconds a started passkey ceremony, and its binding cookie, stay redeemable.
pub(crate) const CEREMONY_LIFETIME: i64 = 300;
/// Seconds a browser setup session lasts during first-run onboarding.
pub(crate) const SETUP_SESSION_LIFETIME: i64 = 3600;
/// Seconds a passkey browser session lasts, unless a day passes unused.
pub(crate) const BROWSER_SESSION_LIFETIME: i64 = 7 * DAY;
/// Capacity of each in-memory pending map (ceremonies and device logins).
const MAX_PENDING: usize = 1024;
/// Prefix of credential secrets issued since authorization was introduced.
const CREDENTIAL_PREFIX: &str = "pqd_";

/// An invalid origin is invalid input, with the reason as its message.
impl From<piqueld_config::InvalidOrigin> for AuthError {
    fn from(error: piqueld_config::InvalidOrigin) -> Self {
        Self::Invalid(error.0)
    }
}

/// Authentication failure with internal diagnostics retained for logging.
#[derive(Debug, thiserror::Error)]
pub enum AuthError {
    /// Invalid or expired authentication proof.
    #[error("authentication is required or the proof has expired")]
    Unauthorized,
    /// The credential is a paused agent, refused until its owner resumes it.
    #[error("this agent is paused")]
    AgentPaused,
    /// Invalid input or an unavailable operation.
    #[error("{0}")]
    Invalid(&'static str),
    /// The caller may not perform the action.
    #[error(transparent)]
    Denied(#[from] piqueld_core::access::Denied),
    /// Bounded pending authentication capacity has been reached.
    #[error("too many pending authentication requests; try again shortly")]
    Busy,
    /// Authentication storage failed or refused the change.
    #[error("authentication storage failed")]
    Store(#[from] piqueld_store::StoreError),
    /// Stored data or challenge encoding failed.
    #[error("authentication encoding failed")]
    Encoding(#[from] serde_json::Error),
    /// Cryptographic authentication proof was rejected.
    #[error("passkey verification failed")]
    Webauthn(#[from] webauthn_rs_core::error::WebauthnError),
    /// First-account setup is closed, so no setup link exists.
    #[error("first-account setup is already completed")]
    SetupCompleted,
    /// First-account setup is still open, so there is no access to recover.
    #[error("first-account setup is not completed")]
    SetupPending,
    /// Operating-system entropy was unavailable.
    #[error("could not generate an authentication secret")]
    Random(#[source] getrandom::Error),
    /// The consumed first-account setup link could not be removed.
    #[error("remove consumed setup link")]
    RemoveSetupLink(#[source] std::io::Error),
    /// The existing setup link file exists but can't be read.
    #[error("read setup link {}", path.display())]
    ReadSetupLink {
        /// The setup link file.
        path: PathBuf,
        /// The I/O failure.
        #[source]
        source: std::io::Error,
    },
    /// The setup link file could not be written.
    #[error("write private setup link")]
    WriteSetupLink(#[source] piqueld_config::directories::PrivateFileError),
    /// The HTTP client fetching OAuth clients' metadata could not be built.
    #[error("build the OAuth client metadata fetcher")]
    OAuthClients(#[source] reqwest::Error),
}
/// Result of an authentication operation.
type Result<T> = std::result::Result<T, AuthError>;

impl AuthError {
    /// A passkey ceremony that cannot finish: unknown, expired, already
    /// finished, of the other kind, or started in another browser. None of
    /// these means the caller's own sign-in is invalid, so it is no 401.
    pub(crate) const fn stale_ceremony() -> Self {
        Self::Invalid("the passkey request expired or was started in another browser; start again")
    }
}

/// The cookies the daemon sets, named per origin by [`Auth::cookie_name`].
#[derive(Clone, Copy, Debug)]
pub(crate) enum AuthCookie {
    /// A browser session's credential secret.
    Session,
    /// Ties a passkey ceremony's finish request to the browser that started it.
    Ceremony,
    /// A short-lived first-run onboarding session, valid only before the first
    /// account exists.
    Setup,
}

impl AuthCookie {
    /// The name before the origin's prefix and port.
    pub(crate) const fn base_name(self) -> &'static str {
        match self {
            Self::Session => "piqueld_session",
            Self::Ceremony => "piqueld_ceremony",
            Self::Setup => "piqueld_setup",
        }
    }
}

/// Shared authentication service, using the control plane's `SQLite` database.
#[derive(Clone)]
pub struct Auth(Arc<Inner>);
/// Shared state behind [`Auth`]. Pending ceremonies and device logins live only
/// in memory, so a restart cancels them.
struct Inner {
    /// Database holding accounts, credentials and sessions.
    store: piqueld_store::Store,
    /// WebAuthn relying party that starts and verifies ceremonies.
    webauthn: WebauthnCore,
    /// Serialized public origin, e.g. `https://piqueld.example.com`.
    origin: String,
    /// Whether the origin is HTTPS, which enables `Secure` and `__Host-` cookies.
    secure: bool,
    /// The origin's explicit port, which names its cookies.
    port: Option<u16>,
    /// Pending passkey ceremonies keyed by their random ceremony ID.
    ceremonies: Mutex<HashMap<String, ceremonies::Pending>>,
    /// Pending CLI device logins keyed by the hash of their device code.
    devices: parking_lot::Mutex<HashMap<String, sessions::Device>>,
    /// Active browser setup sessions keyed by the hash of their cookie secret,
    /// mapping to their expiry in Unix seconds.
    setup_sessions: parking_lot::Mutex<HashMap<String, i64>>,
    /// Limits how often one peer may start ceremonies.
    throttle: Mutex<throttle::Throttle>,
    /// Limits how often one peer may call `/oauth/token`, separate from
    /// interactive sign-in ceremonies.
    oauth_throttle: Mutex<throttle::Throttle>,
    /// When each credential's last-used time was last claimed for refresh,
    /// by credential ID (see `Auth::authenticate`).
    touched: parking_lot::Mutex<HashMap<String, i64>>,
    /// Link written by [`Auth::prepare_setup`] while the installation is unclaimed.
    setup_link: Mutex<Option<String>>,
    /// Path of the `setup-link` file written by [`Auth::prepare_setup`].
    setup_link_path: Mutex<Option<PathBuf>>,
    /// Identifies the link [`Auth::prepare_setup`] wrote (see
    /// [`Auth::setup_id`]).
    setup_id: OnceLock<String>,
    /// What new API tokens may be.
    tokens: TokenPolicy,
    /// OAuth clients' metadata documents.
    clients: oauth::Clients,
}

/// What new API tokens may be. Their longest lifetime is the
/// `auth.max_token_days` setting, read as each is created.
#[derive(Clone, Default)]
pub struct TokenPolicy {
    /// Whether `ingress.private.dashboard_hostname` serves the dashboard
    /// through the apps node, which identifies tailnet peers.
    dashboard_hostname: bool,
    /// The daemon's own tailnet node, which identifies them while it runs.
    node: Option<crate::tailnet::TailnetControl>,
}

impl TokenPolicy {
    /// The policy for `config`, with the daemon's own tailnet `node`.
    #[must_use]
    pub fn new(
        config: &piqueld_config::DaemonConfig,
        node: Option<crate::tailnet::TailnetControl>,
    ) -> Self {
        Self {
            dashboard_hostname: config.ingress.private.dashboard_hostname.is_some(),
            node,
        }
    }

    /// Whether the daemon identifies tailnet peers now, without which a
    /// token bound to a tailnet identity could never be used: through the
    /// apps node behind the dashboard hostname, or the daemon's own node,
    /// pinned or connected and serving.
    #[must_use]
    pub fn tailnet(&self) -> bool {
        self.dashboard_hostname
            || (self.node.as_ref()).is_some_and(crate::tailnet::TailnetControl::identifies_peers)
    }
}

impl Auth {
    /// Initializes authentication and logs how to retrieve first-account setup.
    ///
    /// While no account exists, the setup link is written to `setup-link` in the
    /// data directory and served to `piquelctl setup` over the Unix socket.
    /// # Errors
    /// Returns configuration, database, or setup-file errors.
    pub async fn initialize(
        store: &piqueld_store::Store,
        config: &piqueld_config::DaemonConfig,
        tokens: TokenPolicy,
    ) -> Result<Self> {
        let auth = Self::configured(store, &config.public_url(), tokens)?;
        let path = config.server.data_dir.join("setup-link");
        auth.prepare_setup(&path).await?;
        if auth.0.setup_link.lock().await.is_some() {
            tracing::info!(
                file = %path.display(),
                "first-account setup is open; run `piquelctl setup` to get its link"
            );
        }
        Ok(auth)
    }

    /// Constructs the service for one exact browser origin, without a token
    /// lifetime limit.
    /// # Errors
    /// Rejects origins that `WebAuthn` cannot safely use.
    pub fn new(store: &piqueld_store::Store, public_url: &str) -> Result<Self> {
        Self::configured(store, public_url, TokenPolicy::default())
    }

    /// Constructs the service for one exact browser origin, limiting new API
    /// tokens to `tokens`.
    /// # Errors
    /// Rejects origins that `WebAuthn` cannot safely use.
    pub fn configured(
        store: &piqueld_store::Store,
        public_url: &str,
        tokens: TokenPolicy,
    ) -> Result<Self> {
        let origin = piqueld_config::AuthConfig::validate_origin(public_url)?;
        let host = origin
            .domain()
            .ok_or(AuthError::Invalid("public_url requires a DNS hostname"))?;
        let webauthn = WebauthnCore::new_unsafe_experts_only(
            "piqueld",
            host,
            vec![origin.clone()],
            WEBAUTHN_TIMEOUT,
            Some(false),
            Some(false),
        );
        Ok(Self(Arc::new(Inner {
            store: store.clone(),
            webauthn,
            origin: origin.origin().ascii_serialization(),
            secure: origin.scheme() == "https",
            port: origin.port(),
            ceremonies: Mutex::new(HashMap::new()),
            devices: parking_lot::Mutex::default(),
            setup_sessions: parking_lot::Mutex::default(),
            throttle: Mutex::new(throttle::Throttle::default()),
            oauth_throttle: Mutex::new(throttle::Throttle::default()),
            touched: parking_lot::Mutex::default(),
            setup_link: Mutex::new(None),
            setup_link_path: Mutex::new(None),
            setup_id: OnceLock::new(),
            tokens,
            clients: oauth::Clients::new().map_err(AuthError::OAuthClients)?,
        })))
    }

    /// Creates a private setup link on disk while the installation is unclaimed,
    /// and keeps it in memory for [`Auth::setup_link`]. Repeated startup
    /// preserves the secret of an existing valid link, rebuilding the link for
    /// the current origin; initialized daemons never reopen setup, even if the
    /// user table is manually emptied. The secret is stored only once its
    /// link is written, so a failure leaves the previous link working.
    /// # Errors
    /// Returns filesystem or database errors with their underlying cause,
    /// including a setup file that exists but can't be read.
    pub async fn prepare_setup(&self, path: &Path) -> Result<()> {
        if self.status().await?.initialized {
            return piqueld_config::directories::remove_file(path)
                .await
                .map_err(AuthError::RemoveSetupLink);
        }
        let existing = match tokio::fs::read(path).await {
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Vec::new(),
            read => read.map_err(|source| AuthError::ReadSetupLink {
                path: path.to_path_buf(),
                source,
            })?,
        };
        let existing = String::from_utf8_lossy(&existing);
        let preserved = match existing.trim().split_once("#invite=") {
            Some((_, secret)) if self.invitation(secret).await?.is_some() => Some(secret),
            _ => None,
        };
        let secret = match preserved {
            Some(secret) => secret.to_owned(),
            None => Secret::generate()?.as_str().to_owned(),
        };
        let link = self.link("invite", &secret);
        piqueld_config::directories::PrivateFile::at(path)
            .write(format!("{link}\n"))
            .await
            .map_err(AuthError::WriteSetupLink)?;
        self.0.store.set_setup_secret(&Self::hash(&secret)).await?;
        self.0
            .setup_id
            .get_or_init(|| RotatedSetupLink::setup_id(&secret));
        *self.0.setup_link.lock().await = Some(link);
        *self.0.setup_link_path.lock().await = Some(path.to_path_buf());
        Ok(())
    }

    /// Redeems the first-account setup `secret` to open a short-lived setup
    /// session for this origin, returning the cookie secret to set.
    ///
    /// # Errors
    /// Returns [`AuthError::SetupCompleted`] once the first account exists,
    /// [`AuthError::Unauthorized`] when `secret` does not match, or
    /// [`AuthError::Busy`] when the in-memory session table is full.
    pub(crate) async fn start_setup_session(&self, secret: &str) -> Result<Secret> {
        if self.0.store.auth_initialized().await? {
            return Err(AuthError::SetupCompleted);
        }
        let expected = self.0.store.setup_secret_hash().await?;
        if expected.as_deref() != Some(Self::hash(secret).as_str()) {
            return Err(AuthError::Unauthorized);
        }
        let token = Secret::generate()?;
        let now = now_secs();
        let mut sessions = self.0.setup_sessions.lock();
        sessions.retain(|_, expires| *expires > now);
        if sessions.len() >= MAX_PENDING {
            return Err(AuthError::Busy);
        }
        sessions.insert(Self::hash(token.as_str()), now + SETUP_SESSION_LIFETIME);
        Ok(token)
    }

    /// Whether `secret` names a live setup session while first-account setup
    /// is still open. Clears all setup sessions once the first account exists.
    pub(crate) async fn authenticate_setup(&self, secret: &str) -> Result<bool> {
        if secret.len() != 43 {
            return Ok(false);
        }
        let live = {
            let now = now_secs();
            let sessions = self.0.setup_sessions.lock();
            sessions
                .get(&Self::hash(secret))
                .is_some_and(|expires| *expires > now)
        };
        if !live {
            return Ok(false);
        }
        if self.0.store.auth_initialized().await? {
            self.clear_setup_sessions();
            return Ok(false);
        }
        Ok(true)
    }

    /// Invalidates every in-memory setup session on this daemon.
    pub(crate) fn clear_setup_sessions(&self) {
        self.0.setup_sessions.lock().clear();
    }

    /// Identifies this installation while first-account setup is open,
    /// without revealing the setup secret: the [`RotatedSetupLink::setup_id`]
    /// of the link this process started with. It changes only when piqueld
    /// restarts after the link rotated. `None` before
    /// [`Self::prepare_setup`], or when setup was already done.
    pub(crate) fn setup_id(&self) -> Option<String> {
        self.0.setup_id.get().cloned()
    }

    /// Writes a rotated setup `link` to `setup-link` on disk (when
    /// [`Self::prepare_setup`] recorded its path) before the database commits
    /// its new secret hash, returning a handle that commits the in-memory link
    /// on success or restores the previous file on failure.
    ///
    /// # Errors
    /// Returns [`AuthError::WriteSetupLink`] if writing the file fails.
    pub(crate) async fn stage_setup_link(&self, link: String) -> Result<StagedSetupLink> {
        let path = self.0.setup_link_path.lock().await.clone();
        let previous = self.0.setup_link.lock().await.clone();
        if let Some(path) = &path {
            piqueld_config::directories::PrivateFile::at(path)
                .write(format!("{link}\n"))
                .await
                .map_err(AuthError::WriteSetupLink)?;
        }
        Ok(StagedSetupLink {
            auth: self.clone(),
            path,
            previous,
            link,
        })
    }

    /// Returns the first-account setup link's URL while setup is open.
    /// # Errors
    /// Returns [`AuthError::SetupCompleted`] once the first account exists.
    pub(crate) async fn setup_link(&self) -> Result<String> {
        if self.0.store.auth_initialized().await? {
            return Err(AuthError::SetupCompleted);
        }
        self.0
            .setup_link
            .lock()
            .await
            .clone()
            .ok_or(AuthError::Invalid(
                "first-account setup link is unavailable",
            ))
    }

    /// Charges one public ceremony or device start against the peer's throttle
    /// window, failing with [`AuthError::Busy`] once exhausted.
    pub(crate) async fn admit_start(&self, peer: Option<std::net::IpAddr>) -> Result<()> {
        self.0
            .throttle
            .lock()
            .await
            .admit(peer, std::time::Instant::now())
    }
    /// Charges one OAuth token request against the peer's OAuth throttle
    /// window, separate from interactive sign-in ceremonies, failing with
    /// [`AuthError::Busy`] once exhausted.
    pub(crate) async fn admit_oauth_token(&self, peer: Option<std::net::IpAddr>) -> Result<()> {
        self.0
            .oauth_throttle
            .lock()
            .await
            .admit(peer, std::time::Instant::now())
    }
    /// Reads `N` bytes of operating-system entropy into a buffer wiped from
    /// memory when dropped.
    fn random<const N: usize>() -> Result<zeroize::Zeroizing<[u8; N]>> {
        let mut bytes = zeroize::Zeroizing::new([0_u8; N]);
        getrandom::fill(bytes.as_mut_slice()).map_err(AuthError::Random)?;
        Ok(bytes)
    }
    /// Hashes a secret with SHA-256 for storage and lookup; raw secrets are never
    /// persisted.
    fn hash(value: &str) -> String {
        URL_SAFE_NO_PAD.encode(Sha256::digest(value.as_bytes()))
    }
    /// Generates a time-ordered UUID v7 for new records.
    fn id() -> String {
        uuid::Uuid::now_v7().to_string()
    }
    /// Generates a credential secret, returning it with the record to store.
    /// `grants` limits a scoped credential; `None` acts with the account's
    /// full access. No passkey proved its holder present yet, so it is not
    /// fresh enough for sensitive actions.
    fn new_credential<'a>(
        kind: CredentialKind,
        name: &'a str,
        expires_at: Option<i64>,
        grants: Option<&'a piqueld_core::access::Grants>,
    ) -> Result<(Secret, NewCredential<'a>)> {
        let secret = Secret::credential()?;
        let credential = NewCredential {
            id: Self::id(),
            secret_hash: Self::hash(secret.as_str()),
            kind,
            name,
            expires_at,
            grants,
            authenticated_at: None,
        };
        Ok((secret, credential))
    }
    /// The public origin, as serialized.
    pub(crate) fn origin(&self) -> &str {
        &self.0.origin
    }
    /// Returns the cookie name for this origin. HTTPS origins use the `__Host-`
    /// prefix so sibling subdomains, such as deployed applications, cannot set
    /// or shadow piqueld cookies. Browsers share cookies between the ports of a
    /// host, so an explicit port is part of the name: daemons served on several
    /// ports of one host keep separate sessions.
    ///
    /// ```text
    /// https://piqueld.example       __Host-piqueld_session
    /// https://piqueld.example:8443  __Host-piqueld_session_8443
    /// http://localhost:7845         piqueld_session_7845
    /// ```
    pub(crate) fn cookie_name(&self, cookie: AuthCookie) -> String {
        let prefix = if self.0.secure { "__Host-" } else { "" };
        let name = cookie.base_name();
        match self.0.port {
            Some(port) => format!("{prefix}{name}_{port}"),
            None => format!("{prefix}{name}"),
        }
    }
    /// Builds a strict, `HttpOnly` `Set-Cookie` value holding `secret`, or
    /// empty for `None`, that expires after `age` seconds.
    ///
    /// ```text
    /// __Host-piqueld_session=<secret>; Path=/; HttpOnly; SameSite=Strict; Max-Age=604800; Secure
    /// ```
    pub(crate) fn cookie(&self, cookie: AuthCookie, secret: Option<&Secret>, age: i64) -> String {
        format!(
            "{}={}; Path=/; HttpOnly; SameSite=Strict; Max-Age={age}{}",
            self.cookie_name(cookie),
            secret.map_or("", Secret::as_str),
            if self.0.secure { "; Secure" } else { "" }
        )
    }
    /// Reports whether the first account exists and which public origin is in use.
    pub(crate) async fn status(&self) -> Result<AuthStatus> {
        Ok(AuthStatus {
            initialized: self.0.store.auth_initialized().await?,
            public_url: self.0.origin.clone(),
        })
    }
    /// Enforces username charset and length limits and the display name byte limit.
    fn validate_profile(username: &str, display_name: &str) -> Result<()> {
        if username.is_empty()
            || username.len() > 64
            || !username
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.'))
            || display_name.len() > 200
        {
            return Err(AuthError::Invalid(
                "username must contain 1–64 letters, digits, dots, dashes or underscores; display name must be at most 200 bytes",
            ));
        }
        Ok(())
    }
    /// Requires a passkey name of 1–200 bytes.
    fn validate_passkey_name(name: &str) -> Result<()> {
        if name.is_empty() || name.len() > 200 {
            return Err(AuthError::Invalid("passkey name must contain 1–200 bytes"));
        }
        Ok(())
    }
    /// Describes the live, unused setup secret or invitation matching `secret`.
    async fn invitation(&self, secret: &str) -> Result<Option<piqueld_store::Invitation>> {
        Ok(self.0.store.invitation(&Self::hash(secret)).await?)
    }
}

/// A fresh setup secret's onboarding link, before anything stores it.
pub(crate) struct RotatedSetupLink {
    /// The secret's hash, which the database stores.
    pub(crate) secret_hash: String,
    /// The onboarding link carrying the secret.
    pub(crate) url: String,
    /// What [`Auth::setup_id`] is once piqueld restarts with this link.
    pub(crate) setup_id: String,
}

impl RotatedSetupLink {
    /// Generates a secret and its onboarding link at `origin`, changing no
    /// state.
    ///
    /// # Errors
    /// Returns origin validation or entropy errors.
    pub(crate) fn generate(origin: &str) -> Result<Self> {
        let parsed = piqueld_config::AuthConfig::validate_origin(origin)?;
        let secret = Secret::generate()?;
        let origin = parsed.origin().ascii_serialization();
        Ok(Self {
            secret_hash: Auth::hash(secret.as_str()),
            url: Auth::link_at(&origin, "invite", secret.as_str()),
            setup_id: Self::setup_id(secret.as_str()),
        })
    }

    /// The public identifier of the link carrying `secret`: a hash that
    /// neither reveals it nor equals the stored one.
    fn setup_id(secret: &str) -> String {
        Auth::hash(&format!("setup_id:{secret}"))
    }
}

/// A rotated `setup-link` file written on disk ahead of the matching database
/// commit, so a database failure can restore the previous file cleanly.
pub(crate) struct StagedSetupLink {
    /// Auth handle whose in-memory setup link updates on commit.
    auth: Auth,
    /// On-disk `setup-link` path, when `prepare_setup` recorded one.
    path: Option<PathBuf>,
    /// Previously active setup link, restored on rollback.
    previous: Option<String>,
    /// Newly written setup link, published on commit.
    link: String,
}

impl StagedSetupLink {
    /// Publishes the staged link in memory after the database commit succeeds.
    pub(crate) async fn commit(self) {
        *self.auth.0.setup_link.lock().await = Some(self.link);
    }

    /// Restores the previous `setup-link` file contents when the database
    /// commit fails or setup completed concurrently.
    pub(crate) async fn rollback(self) {
        let (Some(path), Some(previous)) = (self.path, self.previous) else {
            return;
        };
        if let Err(error) = piqueld_config::directories::PrivateFile::at(&path)
            .write(format!("{previous}\n"))
            .await
        {
            tracing::warn!(error = %error.chain_line(), path = %path.display(), "could not restore previous setup-link after failed address change");
        }
    }
}

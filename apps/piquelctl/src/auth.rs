//! Browser-assisted login and private credentials, separate from connection profiles.
use crate::{
    accounts::GrantArgs,
    cli::{Cli, Command},
    error::{CliError, ErrorKind, Result},
    output::{Console, reports::report},
};
use piqueld_client::{
    Client, ClientError,
    auth::{
        DeviceLoginStatus, DeviceStart, DeviceToken, OperatorLink, SensitiveAction, SetupLink,
        SetupLinkAccess, User,
    },
    setup::{SetupAddress, SetupAddressRequest},
};
use piqueld_core::api::ApiErrorCode;
use piqueld_core::wait;
use serde::{Deserialize, Serialize};
use std::{
    collections::BTreeMap,
    io::Write,
    path::{Path, PathBuf},
    time::Duration,
};
use zeroize::Zeroizing;

/// Upper bound for one device login, regardless of the daemon's `expires_in`.
const MAX_DEVICE_LOGIN_SECS: u64 = 15 * 60;
/// How long the credentials lock waits between attempts to take it.
const LOCK_POLL: Duration = Duration::from_millis(50);
/// How long an update waits for another `piquelctl` to release the
/// credentials lock. Tests wait up to an hour, because on a heavily loaded
/// machine their concurrent updates can take minutes to get through it.
const LOCK_WAIT: Duration = Duration::from_secs(if cfg!(test) { 3600 } else { 30 });

/// Private per-user login store (`credentials.json`), keyed by daemon endpoint.
/// Kept separate from profiles so shareable connection config never holds tokens.
#[derive(Default, Serialize, Deserialize)]
pub(crate) struct Credentials {
    /// The saved accounts of each daemon endpoint, keyed by the endpoint's
    /// address.
    endpoints: BTreeMap<String, Endpoint>,
}
/// Saved accounts for one daemon endpoint.
#[derive(Default, Serialize, Deserialize)]
struct Endpoint {
    /// Account ID used when `--account` is not given; empty when none remain.
    selected: String,
    /// Accounts keyed by stable user ID.
    accounts: BTreeMap<String, Account>,
}
/// One saved login: display username and its bearer token.
#[derive(Serialize, Deserialize)]
struct Account {
    /// The account's username, for display.
    username: String,
    /// The account's bearer token, wiped from memory when dropped.
    token: Zeroizing<String>,
}
impl Credentials {
    /// Credentials file location: `PIQUELD_CREDENTIALS_FILE`, else
    /// `$XDG_CONFIG_HOME/piqueld/credentials.json`, else `$HOME/.config/piqueld/credentials.json`.
    fn path() -> Result<PathBuf> {
        if let Some(path) = std::env::var_os("PIQUELD_CREDENTIALS_FILE") {
            return Ok(path.into());
        }
        let directory = crate::support::config_dir().ok_or_else(|| {
            CliError::new(
                ErrorKind::Input,
                "set PIQUELD_CREDENTIALS_FILE or HOME to store login credentials",
            )
        })?;
        Ok(directory.join("credentials.json"))
    }
    /// Reads the credentials file at its default location.
    fn read() -> Result<Self> {
        Self::read_at(&Self::path()?)
    }
    /// Reads credentials from `path`; a missing file is an empty store. So
    /// tokens are never silently exposed or taken from someone else, refuses
    /// a symbolic link, anything but a regular file, a file another user
    /// owns, and one with any group or other permission bits. The file is
    /// read into one buffer sized to it, wiped when dropped, so reading
    /// leaves no unwiped copy of its tokens.
    fn read_at(path: &Path) -> Result<Self> {
        use rustix::fs::OFlags;
        use std::io::Read;
        use std::os::unix::fs::{MetadataExt, OpenOptionsExt, PermissionsExt};
        let refuse = |problem: &str| {
            CliError::new(
                ErrorKind::Input,
                format!("credentials file {} {problem}", path.display()),
            )
        };
        let opened = std::fs::OpenOptions::new()
            .read(true)
            .custom_flags((OFlags::NOFOLLOW | OFlags::NONBLOCK).bits().cast_signed())
            .open(path);
        let mut file = match opened {
            Ok(file) => file,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                return Ok(Self::default());
            }
            Err(error) if error.raw_os_error() == Some(rustix::io::Errno::LOOP.raw_os_error()) => {
                return Err(refuse("must not be a symbolic link"));
            }
            Err(error) => return Err(Self::io_error(path, &error)),
        };
        let metadata = file.metadata().map_err(|e| Self::io_error(path, &e))?;
        if !metadata.is_file() {
            return Err(refuse("must be a regular file"));
        }
        if metadata.uid() != rustix::process::geteuid().as_raw() {
            return Err(refuse("must be owned by you"));
        }
        if metadata.permissions().mode() & 0o077 != 0 {
            return Err(refuse("must be readable only by its owner (chmod 600)"));
        }
        let size = usize::try_from(metadata.len()).unwrap_or_default();
        let mut contents = Zeroizing::new(Vec::with_capacity(size.saturating_add(1)));
        file.read_to_end(&mut contents)
            .map_err(|e| Self::io_error(path, &e))?;
        serde_json::from_slice(&contents)
            .map_err(|e| CliError::new(ErrorKind::Input, format!("read credentials file: {e}")))
    }
    /// Reports a credential-file I/O failure with the file's path, so it is not
    /// mistaken for an output write error.
    fn io_error(path: &Path, error: &std::io::Error) -> CliError {
        CliError::new(
            ErrorKind::General,
            format!("credentials file {}: {error}", path.display()),
        )
    }
    /// Lock a stable sidecar (never the atomically replaced credentials inode)
    /// across the whole read/modify/write. Network requests happen outside it.
    /// The new contents are written to a synced temp file and renamed over `path`,
    /// so readers never observe a partial file.
    fn update_at(path: &Path, update: impl FnOnce(&mut Self) -> Result<()>) -> Result<()> {
        let _lock = Self::lock_at(path)?;
        let mut credentials = Self::read_at(path)?;
        update(&mut credentials)?;
        credentials
            .write_at(path)
            .map_err(|e| Self::io_error(path, &e))
    }
    /// Creates the parent directory, private to you, and takes an exclusive
    /// lock on the sidecar `<path>.lock`, held until the returned file is
    /// dropped. Fails after `LOCK_WAIT` rather than hang behind a stuck
    /// `piquelctl`.
    fn lock_at(path: &Path) -> Result<std::fs::File> {
        use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt};
        let io_error = |error| Self::io_error(path, &error);
        std::fs::DirBuilder::new()
            .recursive(true)
            .mode(0o700)
            .create(Self::parent(path))
            .map_err(io_error)?;
        let mut lock_path = path.as_os_str().to_owned();
        lock_path.push(".lock");
        let lock = std::fs::OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .mode(0o600)
            .open(PathBuf::from(lock_path))
            .map_err(io_error)?;
        let deadline = std::time::Instant::now() + LOCK_WAIT;
        loop {
            match lock.try_lock() {
                Ok(()) => return Ok(lock),
                Err(std::fs::TryLockError::WouldBlock) if std::time::Instant::now() < deadline => {
                    #[expect(
                        clippy::disallowed_methods,
                        reason = "Taking the lock is synchronous, so it cannot await `wait::pause`."
                    )]
                    std::thread::sleep(LOCK_POLL);
                }
                Err(std::fs::TryLockError::WouldBlock) => {
                    return Err(CliError::new(
                        ErrorKind::Unavailable,
                        format!(
                            "credentials file {} is locked by another piquelctl; try again once it finishes",
                            path.display()
                        ),
                    ));
                }
                Err(std::fs::TryLockError::Error(error)) => return Err(io_error(error)),
            }
        }
    }
    /// Writes to a synced temp file beside `path`, renames it over `path`,
    /// then syncs the directory so the rename survives a crash.
    fn write_at(&self, path: &Path) -> std::io::Result<()> {
        let mut file = tempfile::NamedTempFile::new_in(Self::parent(path))?;
        serde_json::to_writer(&mut file, self).map_err(std::io::Error::other)?;
        file.flush()?;
        file.as_file().sync_all()?;
        file.persist(path).map_err(|e| e.error)?;
        std::fs::File::open(Self::parent(path))?.sync_all()
    }
    /// Directory holding `path`, or `.` for a bare file name.
    fn parent(path: &Path) -> &Path {
        path.parent()
            .filter(|p| !p.as_os_str().is_empty())
            .unwrap_or_else(|| Path::new("."))
    }
    /// Removes account `id` under endpoint `key` only if it still holds `token`,
    /// then reselects the first remaining account if the selected one is gone.
    fn remove(&mut self, key: &str, id: &str, token: &str) {
        if let Some(endpoint) = self.endpoints.get_mut(key) {
            if endpoint
                .accounts
                .get(id)
                .is_some_and(|account| *account.token == token)
            {
                endpoint.accounts.remove(id);
            }
            if !endpoint.accounts.contains_key(&endpoint.selected) {
                endpoint.selected = endpoint.accounts.keys().next().cloned().unwrap_or_default();
            }
        }
    }
    /// Finds the active account for the CLI's endpoint: `--account` if given,
    /// else the endpoint's selected account. Like `account` commands, it
    /// matches an ID first, then a username ignoring case, since a username
    /// may equal another account's ID. Returns `(id, account)`. An explicit
    /// `--account` with no match is an error rather than an anonymous request.
    fn selected<'a>(&'a self, cli: &Cli) -> Result<Option<(&'a str, &'a Account)>> {
        let endpoint = self.endpoints.get(&cli.endpoint().key());
        let account = endpoint.and_then(|endpoint| {
            let selected = cli.auth.account.as_deref().unwrap_or(&endpoint.selected);
            endpoint
                .accounts
                .get_key_value(selected)
                .or_else(|| {
                    endpoint
                        .accounts
                        .iter()
                        .find(|(_, account)| account.username.eq_ignore_ascii_case(selected))
                })
                .map(|(id, account)| (id.as_str(), account))
        });
        if cli.auth.account.is_some() && account.is_none() {
            return Err(CliError::new(
                ErrorKind::Input,
                "no saved login for this account and daemon; run piquelctl login",
            ));
        }
        Ok(account)
    }
    /// Saves the new username of account `id` after `account update` renames
    /// it, so `--account` finds its login by the new name. Does nothing, and
    /// creates no file, without a saved login for it on this daemon.
    pub(crate) fn rename(cli: &Cli, id: &str, username: &str) -> Result<()> {
        let Ok(path) = Self::path() else {
            return Ok(());
        };
        let key = cli.endpoint().key();
        if Self::read_at(&path)?.login(&key, id).is_none() {
            return Ok(());
        }
        Self::update_at(&path, |credentials| {
            if let Some(account) = credentials.login(&key, id) {
                username.clone_into(&mut account.username);
            }
            Ok(())
        })
    }
    /// The saved login of account `id` under endpoint `key`.
    fn login(&mut self, key: &str, id: &str) -> Option<&mut Account> {
        self.endpoints.get_mut(key)?.accounts.get_mut(id)
    }
    /// Adds a bearer token to `client`: `PIQUELD_TOKEN` wins over the saved login.
    /// `login` skips this, and so do the host operator's socket commands
    /// (`setup`, `recover-admin`, `sign-in-link`), which the daemon
    /// serves only to requests without a credential: a saved login, even a
    /// revoked one, must not lock root out of recovery. Without any token the
    /// client is returned unchanged.
    pub(crate) fn attach(cli: &Cli, client: Client) -> Result<Client> {
        if matches!(
            cli.command,
            Command::Login { .. }
                | Command::Setup { .. }
                | Command::RecoverAdmin
                | Command::SignInLink
        ) {
            return Ok(client);
        }
        match Self::token(cli)?.0 {
            Some(token) => Ok(client.with_bearer(&token)?),
            None => Ok(client),
        }
    }
    /// The bearer token requests send, wiped from memory when dropped, and
    /// where it comes from.
    pub(crate) fn token(cli: &Cli) -> Result<(Option<Zeroizing<String>>, TokenSource)> {
        match std::env::var("PIQUELD_TOKEN") {
            Ok(token) => Ok((Some(Zeroizing::new(token)), TokenSource::Environment)),
            Err(std::env::VarError::NotPresent) => {
                let path = Self::path()?;
                Ok(match Self::read_at(&path)?.selected(cli)? {
                    Some((_, account)) => (
                        Some(account.token.clone()),
                        TokenSource::Saved {
                            username: account.username.clone(),
                            path,
                        },
                    ),
                    None => (None, TokenSource::None),
                })
            }
            Err(_) => Err(CliError::new(
                ErrorKind::Input,
                "PIQUELD_TOKEN must contain valid text",
            )),
        }
    }
}
/// Where the bearer token requests send comes from.
///
/// ```text
/// environment variable PIQUELD_TOKEN
/// saved login "alice" in ~/.config/piqueld/credentials.json
/// none
/// ```
pub(crate) enum TokenSource {
    /// The `PIQUELD_TOKEN` environment variable.
    Environment,
    /// A login saved in the credentials file.
    Saved {
        /// The saved login's username.
        username: String,
        /// The credentials file it was read from.
        path: PathBuf,
    },
    /// No token: requests are sent unauthenticated.
    None,
}
impl std::fmt::Display for TokenSource {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Environment => formatter.write_str("environment variable PIQUELD_TOKEN"),
            Self::Saved { username, path } => {
                write!(formatter, "saved login {username:?} in {}", path.display())
            }
            Self::None => formatter.write_str("none"),
        }
    }
}
report!(User, self, out, {
    out.line(format_args!("{} ({})", self.username, self.id))
});
/// How long `piquelctl setup --localhost` waits for piqueld to restart.
const RESTART_TIMEOUT: Duration = Duration::from_secs(60);
/// How often `piquelctl setup --localhost` checks whether piqueld is back.
const RESTART_POLL: Duration = Duration::from_secs(1);
/// Why nothing serves the setup link while `server.listen_mode` is `off`, and
/// how to serve it.
const LISTENER_OFF: &str = "piqueld serves no browser address yet: the dashboard is on localhost, and \
server.listen_mode is off. Set server.listen_mode = \"localhost\" in piqueld's configuration file \
(services.piqueld.settings.server.listen_mode on NixOS), or configure [tailscale] to serve it on your \
tailnet, restart piqueld, then run `piquelctl setup` again.";
/// Setup is open: the first account doesn't exist yet.
#[derive(Serialize)]
#[serde(tag = "state", rename = "open")]
struct SetupOpen {
    /// The one-time link that opens setup in a browser.
    url: String,
    /// How a browser reaches it.
    access: SetupLinkAccess,
}

/// Setup is done: the first account exists.
#[derive(Serialize)]
#[serde(tag = "state", rename = "done")]
struct SetupDone {}

report!(once SetupOpen, self, out, { out.line(&self.url) });
report!(SetupDone, self, out, {
    out.line(
        "Setup is done: the first account exists. Sign in to the dashboard with your passkey, or sign this CLI in with `piquelctl login`.",
    )
});
report!(once OperatorLink, self, out, { out.line(&self.url) });
impl Console {
    /// Prints a link issued to the host operator after `warning` about what it
    /// grants.
    fn operator_link(&mut self, link: &OperatorLink, warning: &str) -> Result<()> {
        self.warning(warning)?;
        self.emit(link)
    }
}
impl Cli {
    /// Refuses `command` locally unless it will reach the daemon's Unix socket,
    /// the only transport serving it.
    fn require_socket(&self, command: &str) -> Result<()> {
        if self.url.is_some() {
            return Err(CliError::new(
                ErrorKind::Input,
                format!("{command} is only served over the daemon's Unix socket; use --socket"),
            ));
        }
        Ok(())
    }

    /// Prints the link that opens setup, first moving the dashboard back to
    /// the localhost listener when `localhost` is set, and opens it in a
    /// browser when `open` is set. Warns when the link's address is pending.
    /// Without `localhost`, says setup is done once the first account exists.
    ///
    /// # Errors
    /// A conflict naming what to configure when nothing serves the link, the
    /// errors of moving the dashboard back to localhost, or the daemon's
    /// error.
    pub(crate) async fn setup(
        &self,
        client: &Client,
        console: &mut Console,
        open: bool,
        localhost: bool,
    ) -> Result<()> {
        self.require_socket("setup")?;
        let link = if localhost {
            Self::move_to_localhost(client, console).await?
        } else {
            match client.auth_setup_link().await {
                Ok(link) => link,
                Err(ClientError::Api { error, .. })
                    if error.code == ApiErrorCode::SetupCompleted =>
                {
                    return console.emit(&SetupDone {});
                }
                Err(error) => return Err(error.into()),
            }
        };
        match link.access {
            SetupLinkAccess::ListenerOff => {
                return Err(CliError::new(ErrorKind::Conflict, LISTENER_OFF));
            }
            SetupLinkAccess::Pending { listener } => console.warning(format_args!(
                "piqueld doesn't serve this address yet: its tailnet node or private gateway isn't running. {}",
                if listener.is_some() {
                    "If it never comes up, move the dashboard back with `sudo piquelctl setup --localhost`."
                } else {
                    "If it never comes up, set server.listen_mode = \"localhost\", restart piqueld, and move the dashboard back with `sudo piquelctl setup --localhost`."
                }
            ))?,
            SetupLinkAccess::Localhost { .. } | SetupLinkAccess::Origin => {}
        }
        let setup = SetupOpen {
            url: link.url,
            access: link.access,
        };
        console.emit(&setup)?;
        if let SetupLinkAccess::Localhost { port } = setup.access {
            console.info(format_args!(
                "To open it from another computer, forward its port first: ssh -L {port}:localhost:{port} <host>, with the host you reach this one at over SSH"
            ))?;
        }
        if open {
            crate::support::open_in_browser(&setup.url)?;
        }
        Ok(())
    }

    /// Moves the dashboard back to the localhost listener through the setup
    /// API, keeping the MCP hostname. Returns the current link when no
    /// restart is needed, else the link the restarted daemon serves: one at
    /// the listener, or, from a daemon too old to say, any once piqueld was
    /// seen down: its socket refused the connection.
    ///
    /// # Errors
    /// Unauthorized unless run as root or piqueld's user, a conflict once
    /// setup is done, even when it completes while piqueld restarts, and
    /// unavailable when piqueld isn't back within [`RESTART_TIMEOUT`]. Other
    /// errors while piqueld restarts are retried.
    async fn move_to_localhost(client: &Client, console: &mut Console) -> Result<SetupLink> {
        let status = client.setup_status().await.map_err(|error| match error {
            ClientError::Api { error, .. } if error.code == ApiErrorCode::AuthenticationRequired => {
                CliError::new(
                    ErrorKind::Unauthorized,
                    "moving the dashboard back to localhost needs root or piqueld's user: run `sudo piquelctl setup --localhost`",
                )
            }
            error => error.into(),
        })?;
        let moved = client
            .setup_set_address(&SetupAddressRequest {
                address: SetupAddress::Localhost,
                mcp_hostname: status.addresses.mcp_hostname,
            })
            .await?;
        let Some(url) = moved.onboarding_url else {
            return Ok(client.auth_setup_link().await?);
        };
        let _waiting = crate::support::Waiting::start();
        let progress = console.start_task(&format!("piqueld is restarting at {}", moved.url));
        progress.update("waiting for it to serve the new link");
        let went_down = std::cell::Cell::new(false);
        let link = wait::poll_until(RESTART_TIMEOUT, RESTART_POLL, || {
            let (url, went_down) = (&url, &went_down);
            async move {
                match client.auth_setup_link().await {
                    Ok(link)
                        if link.url == *url
                            && match link.access {
                                SetupLinkAccess::Localhost { .. } => true,
                                SetupLinkAccess::Pending { .. } => false,
                                SetupLinkAccess::Origin | SetupLinkAccess::ListenerOff => {
                                    went_down.get()
                                }
                            } =>
                    {
                        Some(Ok(link))
                    }
                    Err(error)
                        if matches!(&error, ClientError::Api { error: body, .. }
                            if body.code == ApiErrorCode::SetupCompleted) =>
                    {
                        Some(Err(error))
                    }
                    Err(ClientError::Transport {
                        kind: piqueld_client::TransportFailure::Connect(_),
                        ..
                    }) => {
                        went_down.set(true);
                        None
                    }
                    Ok(_) | Err(_) => None,
                }
            }
        })
        .await
        .transpose()
        .map_err(CliError::from)
        .and_then(|link| {
            link.ok_or_else(|| {
                CliError::new(
                    ErrorKind::Unavailable,
                    format!(
                        "piqueld didn't come back at localhost within {}s; check its logs, then print the new link with `piquelctl setup`",
                        RESTART_TIMEOUT.as_secs()
                    ),
                )
            })
        });
        progress.settle(link, |_| "back".to_owned())
    }

    /// Prints a one-time admin recovery link. The daemon serves it only over its
    /// Unix socket to root or its own user, so run this with `sudo` on the
    /// daemon host.
    pub(crate) async fn recover_admin(&self, client: &Client, console: &mut Console) -> Result<()> {
        self.require_socket("recover-admin")?;
        let link = client.auth_recover_admin().await?;
        console.operator_link(
            &link,
            "this link creates a new administrator account and works once within 24 hours; \
         open it in a browser and register a passkey. It was recorded as a security event, \
         which notifies administrators when security notifications are enabled.",
        )
    }

    /// Prints a one-time link that signs a browser in as the host operator. Like
    /// `recover-admin`, the daemon serves it only over its Unix socket to root or
    /// its own user.
    pub(crate) async fn sign_in_link(&self, client: &Client, console: &mut Console) -> Result<()> {
        self.require_socket("sign-in-link")?;
        let link = client.auth_sign_in_link().await?;
        console.operator_link(
            &link,
            "this link signs a browser in as the host operator, with full access, for 12 hours; \
         it works once within 10 minutes. It was recorded as a security event, \
         which notifies administrators when security notifications are enabled.",
        )
    }

    /// Runs the browser device-code login:
    /// 1. Refuses when the daemon has no first account yet (that needs the setup link).
    /// 2. Starts a device login and waits for its approval (see [`Approval::wait`]).
    /// 3. Saves the token as the endpoint's selected account and emits it.
    ///
    /// A limited login stops before anyone can approve it unless the daemon echoes
    /// the requested grants: older daemons ignore them and would issue full access.
    pub(crate) async fn login(
        &self,
        limit: &GrantArgs,
        client: &Client,
        console: &mut Console,
    ) -> Result<()> {
        let status = client.auth_status().await?;
        if !status.initialized {
            return Err(CliError::new(
                ErrorKind::Input,
                "daemon needs its first account; run piquelctl setup on the daemon host",
            ));
        }
        let limit = if limit.is_empty() {
            None
        } else {
            Some(limit.grants_by_id()?)
        };
        let start = client.auth_device_start(limit.clone()).await?;
        if start.grants != limit {
            return Err(CliError::new(
                ErrorKind::General,
                "the daemon ignored the requested access; it predates limited logins",
            ));
        }
        let result = Approval::Login.wait(client, console, &start).await?;
        let user = result
            .user
            .ok_or_else(|| CliError::new(ErrorKind::General, "device login omitted account"))?;
        let token = result
            .token
            .map(Zeroizing::new)
            .ok_or_else(|| CliError::new(ErrorKind::General, "device login omitted credential"))?;
        Credentials::update_at(&Credentials::path()?, |credentials| {
            let endpoint = credentials
                .endpoints
                .entry(self.endpoint().key())
                .or_default();
            endpoint.selected.clone_from(&user.id);
            endpoint.accounts.insert(
                user.id.clone(),
                Account {
                    username: user.username.clone(),
                    token,
                },
            );
            Ok(())
        })?;
        console.emit(&user)
    }

    /// Revokes the current credential on the daemon, then drops its saved copy.
    /// A 401 counts as already revoked. With `PIQUELD_TOKEN` set, only the
    /// environment token is revoked and the credentials file is left untouched.
    /// Without either, there is nothing to revoke and no request is sent.
    pub(crate) async fn logout(&self, client: &Client, console: &mut Console) -> Result<()> {
        let environment = std::env::var_os("PIQUELD_TOKEN").is_some();
        let saved = if environment {
            None
        } else {
            Credentials::read()?
                .selected(self)?
                .map(|(id, account)| (id.to_owned(), account.token.clone()))
        };
        let client = match &saved {
            Some((_, token)) => client.clone().with_bearer(token)?,
            None if environment => client.clone(),
            None => return console.info("No saved login for this daemon"),
        };
        let revoked = match client.auth_logout().await {
            Ok(_) => true,
            Err(ClientError::Api {
                status: http::StatusCode::UNAUTHORIZED,
                ..
            }) => false,
            Err(error) => return Err(error.into()),
        };
        if let Some((id, token)) = saved {
            Credentials::update_at(&Credentials::path()?, |credentials| {
                credentials.remove(&self.endpoint().key(), &id, &token);
                Ok(())
            })?;
        }
        console.info(match (revoked, environment) {
            (true, _) => "Signed out",
            (false, true) => "PIQUELD_TOKEN had already expired or been revoked",
            (false, false) => {
                "This login had already expired or been revoked; removed its saved copy"
            }
        })
    }
}
/// Sends `request`, made for `action`. When the daemon asks this CLI login
/// to confirm with a passkey first (403 `reauthentication_required` with
/// `step_up`), it has changed nothing: the login is confirmed in a browser,
/// like `piquelctl login` signs in, and `request` is sent once more. It never
/// waits with `--noninteractive`, and API tokens, which can't confirm, get
/// the refusal as it is.
pub(crate) async fn confirmed<T, F>(
    client: &Client,
    console: &mut Console,
    action: SensitiveAction,
    request: impl Fn() -> F,
) -> Result<T>
where
    F: Future<Output = std::result::Result<T, ClientError>>,
{
    match request().await {
        Err(error) if error.step_up() && console.interactive() => {
            let start = client.auth_device_confirm(action).await?;
            Approval::Confirm(action)
                .wait(client, console, &start)
                .await?;
            Ok(request().await?)
        }
        result => Ok(result?),
    }
}
/// What a device request waits for a browser to approve: signing in a new
/// login, or confirming this one with a passkey before an action.
#[derive(Clone, Copy)]
enum Approval {
    /// Signing in a new login.
    Login,
    /// Confirming the current login with a passkey before the given sensitive
    /// action.
    Confirm(SensitiveAction),
}

impl Approval {
    /// The instructions printed while waiting, after the link and code.
    fn instructions(self, start: &DeviceStart, requester: &str) -> Vec<String> {
        match self {
            Self::Login => vec![
                format!("The daemon sees this login coming from: {requester}"),
                "Waiting for passkey login…".into(),
            ],
            Self::Confirm(action) => {
                let mut lines = vec![format!(
                    "The daemon sees this confirmation coming from: {requester}"
                )];
                if let Some(confirms) = &start.confirms {
                    lines.push(format!("The page names this login: {}", confirms.login));
                }
                lines.push(format!(
                    "Waiting for you to confirm this login with your passkey, to {}…",
                    action.description()
                ));
                lines
            }
        }
    }

    /// Why the wait ended without approval: `(expired, cancelled)`.
    const fn failures(self) -> (&'static str, &'static str) {
        match self {
            Self::Login => (
                "login expired; run piquelctl login again",
                "login cancelled",
            ),
            Self::Confirm(_) => (
                "passkey confirmation expired; run the command again",
                "passkey confirmation cancelled; nothing was changed",
            ),
        }
    }

    /// Waits for device request `start` to be approved in a browser:
    /// 1. Prints the verification URL (with the code filled in when the
    ///    daemon supports it), the code, and the requester address.
    /// 2. Polls at the daemon's interval (backing off on `slow_down`) until
    ///    complete, returning the result.
    ///
    /// Bounded by the daemon's `expires_in` (capped at
    /// `MAX_DEVICE_LOGIN_SECS`) and Ctrl-C rather than the whole-command
    /// `--timeout`, since approval waits on the operator. Each individual
    /// request still uses `--timeout`.
    async fn wait(
        self,
        client: &Client,
        console: &mut Console,
        start: &DeviceStart,
    ) -> Result<DeviceToken> {
        let (link, code) = match &start.verification_uri_complete {
            Some(link) => (link, "Check the page shows code"),
            None => (&start.verification_uri, "Enter code"),
        };
        let requester = start
            .requester
            .as_deref()
            .unwrap_or("the daemon's local Unix socket");
        let mut lines = vec![
            format!("Open {link}"),
            format!("{code}: {}", start.user_code),
        ];
        lines.extend(self.instructions(start, requester));
        console.prompt_lines(&lines)?;
        let finish = async {
            let mut interval = u64::from(start.interval).max(1);
            loop {
                wait::pause(Duration::from_secs(interval)).await;
                let result = client.auth_device_poll(&start.device_code).await?;
                match DeviceLoginStatus::parse(&result.status) {
                    Some(DeviceLoginStatus::AuthorizationPending) => {}
                    Some(DeviceLoginStatus::SlowDown) => interval += 5,
                    Some(DeviceLoginStatus::Complete) => return Ok(result),
                    None => {
                        return Err(CliError::new(
                            ErrorKind::General,
                            "unexpected device login response",
                        ));
                    }
                }
            }
        };
        let expiry = Duration::from_secs(u64::from(start.expires_in).min(MAX_DEVICE_LOGIN_SECS));
        let (expired, cancelled) = self.failures();
        crate::support::interactive(async {
            tokio::select! {
                result = finish => result,
                () = wait::pause(expiry) => Err(CliError::new(ErrorKind::Input, expired)),
                error = CliError::on_interrupt(cancelled) => Err(error),
            }
        })
        .await
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use clap::Parser;

    #[test]
    fn credential_io_errors_name_the_credentials_file() {
        let dir = tempfile::tempdir().expect("the temp dir is created");
        let blocker = dir.path().join("not-a-directory");
        std::fs::write(&blocker, "").expect("the file is written");
        let path = blocker.join("credentials.json");
        let error =
            Credentials::update_at(&path, |_| Ok(())).expect_err("the blocked update fails");
        assert!(
            error
                .to_string()
                .starts_with(&format!("credentials file {}: ", path.display())),
            "{error}"
        );
    }

    #[test]
    fn credentials_must_be_a_regular_file_not_a_link() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().expect("the temp dir is created");
        let real = dir.path().join("real.json");
        std::fs::write(&real, "{\"endpoints\":{}}").expect("the file is written");
        std::fs::set_permissions(&real, std::fs::Permissions::from_mode(0o600))
            .expect("the permissions are set");
        let link = dir.path().join("credentials.json");
        std::os::unix::fs::symlink(&real, &link).expect("the symlink is created");
        let fifo = dir.path().join("fifo.json");
        let made = std::process::Command::new("mkfifo")
            .arg(&fifo)
            .status()
            .expect("mkfifo runs");
        assert!(made.success());
        for (path, problem) in [
            (link, "must not be a symbolic link"),
            (dir.path().to_owned(), "must be a regular file"),
            (fifo, "must be a regular file"),
        ] {
            let error = Credentials::read_at(&path).err().expect("refused");
            assert!(error.to_string().ends_with(problem), "{error}");
        }
        Credentials::read_at(&real).expect("`Credentials::read_at` should succeed");
    }

    #[test]
    fn account_selection_prefers_ids_then_usernames_in_any_case() {
        let mut credentials = Credentials::default();
        let endpoint = credentials
            .endpoints
            .entry("unix:/run/piqueld/piqueld.sock".into())
            .or_default();
        for (id, username) in [("alice-id", "bob-id"), ("bob-id", "Bob")] {
            endpoint.accounts.insert(
                id.into(),
                Account {
                    username: username.into(),
                    token: Zeroizing::new(id.into()),
                },
            );
        }
        for (account, id) in [
            ("bob-id", "bob-id"),
            ("BOB", "bob-id"),
            ("BOB-ID", "alice-id"),
        ] {
            let cli = Cli::try_parse_from(["piquelctl", "--account", account, "whoami"])
                .expect("the arguments parse");
            let selected = credentials
                .selected(&cli)
                .expect("an account is selected")
                .map(|(id, _)| id);
            assert_eq!(selected, Some(id), "{account}");
        }
    }

    #[test]
    fn concurrent_credential_updates_preserve_every_login() {
        let dir = tempfile::tempdir().expect("the temp dir is created");
        let path = dir.path().join("credentials.json");
        let barrier = std::sync::Barrier::new(16);
        std::thread::scope(|scope| {
            for index in 0..16 {
                let path = &path;
                let barrier = &barrier;
                scope.spawn(move || {
                    barrier.wait();
                    Credentials::update_at(path, |credentials| {
                        let endpoint = credentials.endpoints.entry("daemon".into()).or_default();
                        let id = index.to_string();
                        endpoint.accounts.insert(
                            id.clone(),
                            Account {
                                username: id,
                                token: Zeroizing::new("secret".into()),
                            },
                        );
                        Ok(())
                    })
                    .expect("the credentials update");
                });
            }
        });
        assert_eq!(
            Credentials::read_at(&path)
                .expect("the credentials are read")
                .endpoints["daemon"]
                .accounts
                .len(),
            16
        );
    }

    #[test]
    fn logout_keeps_a_concurrent_replacement_login() {
        let mut credentials = Credentials::default();
        let endpoint = credentials.endpoints.entry("daemon".into()).or_default();
        endpoint.selected = "alice".into();
        endpoint.accounts.insert(
            "alice".into(),
            Account {
                username: "alice".into(),
                token: Zeroizing::new("new".into()),
            },
        );
        credentials.remove("daemon", "alice", "old");
        assert_eq!(
            credentials.endpoints["daemon"].accounts["alice"]
                .token
                .as_str(),
            "new"
        );
        credentials.remove("daemon", "alice", "new");
        assert!(credentials.endpoints["daemon"].accounts.is_empty());
    }
}

//! Shared helpers: blocking operator input, file reading, retries, and small
//! formatting utilities.
use crate::{
    error::{CliError, ErrorKind, Result},
    output::Console,
};
use axum::response::Redirect;
use parking_lot::Mutex;
use piqueld_client::ClientError;
use piqueld_core::{manifest::ValidatedTemplate, wait};
use rustix::termios::{LocalModes, OptionalActions, Termios, tcgetattr, tcsetattr};
use serde_json::json;
use std::{
    fmt,
    future::Future,
    io::{self, BufRead, IsTerminal, Read, Write},
    num::NonZeroU64,
    path::{Path, PathBuf},
    sync::{
        Arc,
        atomic::{AtomicBool, AtomicU64, Ordering},
    },
    time::Duration,
};
use tokio::sync::Notify;

/// Daemon socket used when no socket or URL is configured.
pub(crate) const DEFAULT_SOCKET: &str = "/run/piqueld/piqueld.sock";
/// Page size for exhaustive application listing (the API maximum).
pub(crate) const PAGE_SIZE: u16 = piqueld_client::MAX_PAGE_SIZE;
/// Delay before the first operation status poll; it doubles after each one,
/// up to `MAX_POLL_INTERVAL`.
pub(crate) const POLL_INTERVAL: Duration = Duration::from_millis(250);
/// Longest delay between operation status polls.
pub(crate) const MAX_POLL_INTERVAL: Duration = Duration::from_secs(2);
/// Delay between readiness polls once an operation ended; each one observes
/// the runtime, and the daemon checks routes far less often.
pub(crate) const SETTLE_INTERVAL: Duration = Duration::from_secs(1);
/// How long a live stream, such as an operation's timeline or followed logs,
/// may stay silent before it counts as dropped: the daemon sends a keep-alive
/// every 15 seconds.
pub(crate) const STREAM_IDLE: Duration = Duration::from_secs(45);

/// `--cursor` and `--limit` of a command that reads one page of a list;
/// `///` on fields is user-facing help.
#[derive(Debug, clap::Args)]
pub(crate) struct PageArgs {
    /// Read the page after this cursor, which the previous page printed.
    #[arg(long)]
    pub(crate) cursor: Option<String>,
    /// Show at most this many items, from 1 to 100.
    #[arg(long, default_value_t = piqueld_client::DEFAULT_PAGE_SIZE, value_parser = clap::value_parser!(u16).range(1..=i64::from(piqueld_client::MAX_PAGE_SIZE)))]
    pub(crate) limit: u16,
}

/// Set while a blocking operator read or an `exec` session is in progress;
/// see `interactive`.
static INTERACTION_ACTIVE: AtomicBool = AtomicBool::new(false);
/// Set while the command ends itself on Ctrl-C; see [`interruptible`].
static HANDLES_INTERRUPTS: AtomicBool = AtomicBool::new(false);
/// The current [`Waiting`]'s number, or 0 while the command doesn't wait.
static WAITING: AtomicU64 = AtomicU64::new(0);
/// The number the last [`Waiting`] took.
static WAITS: AtomicU64 = AtomicU64::new(0);
/// Wakes the timeout supervisor in `main` when `INTERACTION_ACTIVE` flips or
/// a wait starts or ends.
static INTERACTION_CHANGED: Notify = Notify::const_new();

/// Updates the interaction flag and wakes the supervisor.
fn set_interaction(active: bool) {
    INTERACTION_ACTIVE.store(active, Ordering::SeqCst);
    INTERACTION_CHANGED.notify_one();
}

/// Returns whether an interactive prompt or session is currently waiting on
/// the operator; the surrounding command timeout must not consume budget
/// meanwhile.
pub(crate) fn interaction_active() -> bool {
    INTERACTION_ACTIVE.load(Ordering::SeqCst)
}

/// Resolves whenever the interaction flag changes, or a wait starts or ends.
pub(crate) async fn interaction_changed() {
    INTERACTION_CHANGED.notified().await;
}

/// Runs `session`, a prompt or an `exec` session, as operator time, which
/// the command timeout doesn't count. If the command is dropped meanwhile,
/// the flag stays set, so `main` exits the process directly: a blocking stdin
/// reader cannot be cancelled.
pub(crate) async fn interactive<T>(session: impl Future<Output = T>) -> T {
    set_interaction(true);
    let output = session.await;
    set_interaction(false);
    output
}

/// Runs `session` as [`interactive`] does, for a session that ends itself on
/// Ctrl-C, SIGTERM or SIGHUP: the supervisor in `main` leaves them to it.
pub(crate) async fn interruptible<T>(session: impl Future<Output = T>) -> T {
    HANDLES_INTERRUPTS.store(true, Ordering::SeqCst);
    let output = interactive(session).await;
    HANDLES_INTERRUPTS.store(false, Ordering::SeqCst);
    output
}

/// Returns whether the command ends itself on Ctrl-C, SIGTERM and SIGHUP.
pub(crate) fn handles_interrupts() -> bool {
    HANDLES_INTERRUPTS.load(Ordering::SeqCst)
}

/// Marks the command as waiting for the daemon until dropped. The supervisor
/// in `main` then suspends the `--timeout` deadline and bounds the wait by
/// `--wait-timeout` instead.
pub(crate) struct Waiting;

/// The code of the last failure the current wait went on through.
static LAST_FAILURE: Mutex<Option<String>> = Mutex::new(None);

impl Waiting {
    /// Marks the command as waiting, clearing the last recorded failure.
    pub(crate) fn start() -> Self {
        *LAST_FAILURE.lock() = None;
        WAITING.store(WAITS.fetch_add(1, Ordering::SeqCst) + 1, Ordering::SeqCst);
        INTERACTION_CHANGED.notify_one();
        Self
    }

    /// Records `code`, a failure the current wait goes on through, so the
    /// timeout error can name it.
    pub(crate) fn failed(code: String) {
        *LAST_FAILURE.lock() = Some(code);
    }

    /// The code of the last failure the current wait went on through.
    pub(crate) fn last_failure() -> Option<String> {
        LAST_FAILURE.lock().clone()
    }

    /// The current wait's number; each wait gets a new one, so one starting
    /// right as another ends is told apart. `None` while not waiting.
    pub(crate) fn current() -> Option<NonZeroU64> {
        NonZeroU64::new(WAITING.load(Ordering::SeqCst))
    }
}

impl Drop for Waiting {
    fn drop(&mut self) {
        WAITING.store(0, Ordering::SeqCst);
        INTERACTION_CHANGED.notify_one();
    }
}

/// How long a browser gets to ask for what [`open_in_browser`] opens,
/// including starting on a busy machine.
const BROWSER_START: Duration = Duration::from_secs(60);
/// How long the answer to the browser gets to reach it, whatever other
/// connections do.
const BROWSER_ANSWER: Duration = Duration::from_secs(1);

/// Opens `url`, which the caller printed, in the default browser, and returns
/// once the browser asked for it. Warns to open it by hand when the page
/// can't be prepared, the opener fails, or after [`BROWSER_START`].
///
/// Other local users can read a process's arguments, and `url` may hold a
/// one-time secret, so the opener only gets the path of a private file, which
/// leads to `url` through a random address served here. The file is deleted
/// on return, and visible in the home directory: Snap browsers can read
/// neither hidden files nor the system's temporary directory.
///
/// # Errors
/// The opener can't be started.
pub(crate) async fn open_in_browser(console: &mut Console, url: &str) -> Result<()> {
    let opener = if cfg!(target_os = "macos") {
        "open"
    } else {
        "xdg-open"
    };
    let failed = |error: io::Error| {
        CliError::new(
            ErrorKind::General,
            format!("could not open a browser with {opener}: {error}"),
        )
    };
    let mut by_hand = |problem: fmt::Arguments<'_>| {
        console.warning(format_args!(
            "could not open the address in a browser: {problem}. Open it yourself."
        ))
    };
    let path = secret_path();
    let prepared = async {
        let listener = tokio::net::TcpListener::bind((std::net::Ipv4Addr::LOCALHOST, 0)).await?;
        let mut page = tempfile::Builder::new()
            .prefix("piquelctl-")
            .suffix(".html")
            .tempfile_in(std::env::home_dir().unwrap_or_else(std::env::temp_dir))?;
        write!(
            page,
            "<!doctype html><meta charset=\"utf-8\"><title>piqueld</title>\
            <meta http-equiv=\"refresh\" content=\"0;url=http://{}{path}\">",
            listener.local_addr()?
        )?;
        io::Result::Ok((listener, page))
    };
    let (listener, page) = match prepared.await {
        Ok(prepared) => prepared,
        Err(error) => return by_hand(format_args!("{error}")),
    };
    let asked = Arc::new(Notify::new());
    let router = axum::Router::new().route(
        &path,
        axum::routing::get({
            let (asked, target) = (Arc::clone(&asked), Redirect::to(url));
            async move || {
                asked.notify_one();
                target
            }
        }),
    );
    let mut opening = tokio::process::Command::new(opener)
        .arg(page.path())
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn()
        .map_err(failed)?;
    let stop = Arc::new(Notify::new());
    let stopped = Arc::clone(&stop);
    let server = axum::serve(listener, router)
        .with_graceful_shutdown(async move { stopped.notified().await })
        .into_future();
    tokio::pin!(server);
    let failure = async {
        let status = opening.wait().await;
        status
            .map(|status| (!status.success()).then_some(status))
            .transpose()
    };
    let problem = tokio::select! {
        biased;
        () = asked.notified() => {
            stop.notify_one();
            let answered = tokio::time::timeout(BROWSER_ANSWER, server).await;
            return answered.unwrap_or(Ok(())).map_err(failed);
        }
        result = &mut server => return result.map_err(failed),
        Some(status) = failure => {
            format!("{opener} failed ({})", status.map_err(failed)?)
        }
        () = wait::pause(BROWSER_START) => {
            format!("none asked for it within {}", format_duration(BROWSER_START))
        }
    };
    by_hand(format_args!("{problem}"))
}

/// A random URL path that can't be guessed, for a page on a loopback port,
/// which every local user can connect to.
pub(crate) fn secret_path() -> String {
    let random_half = || {
        uuid::Uuid::new_v7(uuid::Timestamp::now(uuid::NoContext))
            .as_u64_pair()
            .1
    };
    format!("/{:016x}{:016x}", random_half(), random_half())
}

/// Runs a blocking read of operator input off the async runtime, so the
/// command supervisor in `main` keeps handling Ctrl-C, as operator time (see
/// [`interactive`]).
pub(crate) async fn read_input<T: Send + 'static>(
    what: &str,
    read: impl FnOnce() -> io::Result<T> + Send + 'static,
) -> Result<T> {
    let result = interactive(tokio::task::spawn_blocking(read)).await;
    result.map_err(io::Error::other).flatten().map_err(|error| {
        CliError::new(
            ErrorKind::General,
            format!("could not read {what}: {error}"),
        )
    })
}

impl Console {
    /// Reads `what`, such as a secret value, from `file` verbatim, or from stdin
    /// without one trailing newline, so `echo value |` gives `value`. A terminal
    /// is asked for one line, without echoing it. Reads at most `limit` plus a
    /// CRLF and one byte, so input still too long once the newline is dropped is
    /// detected rather than cut short. Reads run off the runtime, since stdin can
    /// block indefinitely and Ctrl-C must stay responsive.
    pub(crate) async fn read_hidden(
        &mut self,
        what: &'static str,
        file: Option<PathBuf>,
        limit: u64,
    ) -> Result<Vec<u8>> {
        let stdin = file.is_none();
        let terminal = stdin && io::stdin().is_terminal();
        let _hidden = if terminal {
            let mut prompt = what.to_owned();
            if let Some(first) = prompt.get_mut(..1) {
                first.make_ascii_uppercase();
            }
            self.prompt(&format!("{prompt} (hidden): "))?;
            let hide = |mode: &mut Termios| {
                mode.local_modes.remove(LocalModes::ECHO);
                mode.local_modes.insert(LocalModes::ECHONL);
            };
            Some(TerminalMode::enable(hide).map_err(|error| {
                CliError::new(
                    ErrorKind::General,
                    format!("could not hide terminal input: {error}"),
                )
            })?)
        } else {
            None
        };
        let mut value = read_input(what, move || {
            let input: Box<dyn Read> = match file {
                Some(path) => Box::new(std::fs::File::open(path)?),
                None => Box::new(io::stdin()),
            };
            let mut input = io::BufReader::new(input.take(limit + 3));
            let mut bytes = Vec::new();
            if terminal {
                input.read_until(b'\n', &mut bytes)?;
            } else {
                input.read_to_end(&mut bytes)?;
            }
            Ok(bytes)
        })
        .await?;
        if stdin && value.pop_if(|byte| *byte == b'\n').is_some() {
            value.pop_if(|byte| *byte == b'\r');
        }
        Ok(value)
    }

    /// Reads `what`, a credential such as a token or webhook URL, as
    /// [`read_hidden`](Self::read_hidden) does, without the trailing newline
    /// a file usually ends with or surrounding whitespace. Refuses more than
    /// 8 KiB before trimming, so input cut at the read limit is refused rather
    /// than shortened, and text that isn't UTF-8.
    pub(crate) async fn read_credential(
        &mut self,
        what: &'static str,
        file: Option<PathBuf>,
    ) -> Result<String> {
        const LIMIT: usize = 8192;
        let from_file = file.is_some();
        let mut value = self.read_hidden(what, file, LIMIT as u64).await?;
        if from_file && value.pop_if(|byte| *byte == b'\n').is_some() {
            value.pop_if(|byte| *byte == b'\r');
        }
        if value.len() > LIMIT {
            return Err(CliError::new(
                ErrorKind::Input,
                format!("the {what} must be at most {LIMIT} bytes"),
            ));
        }
        let value = std::str::from_utf8(&value).map_err(|error| {
            CliError::new(
                ErrorKind::Input,
                format!("the {what} must be UTF-8 text: {error}"),
            )
        })?;
        Ok(value.trim().to_owned())
    }
}

/// Standard input's terminal in a changed mode, e.g. raw or without echo;
/// dropping it restores the original mode.
pub(crate) struct TerminalMode(Termios);

impl TerminalMode {
    /// Applies `change` to standard input's terminal mode until the guard
    /// drops.
    pub(crate) fn enable(change: impl FnOnce(&mut Termios)) -> io::Result<Self> {
        let original = tcgetattr(io::stdin())?;
        let mut changed = original.clone();
        change(&mut changed);
        tcsetattr(io::stdin(), OptionalActions::Now, &changed)?;
        Ok(Self(original))
    }
}

impl Drop for TerminalMode {
    fn drop(&mut self) {
        #[expect(
            clippy::let_underscore_must_use,
            reason = "`drop` cannot report that the terminal could not be restored"
        )]
        let _ = tcsetattr(io::stdin(), OptionalActions::Now, &self.0);
    }
}

/// Reads a UTF-8 manifest no larger than the daemon accepts in a request
/// body; see [`read_text`].
pub(crate) async fn read_manifest(path: &Path) -> Result<String> {
    read_text(
        path,
        "manifest",
        piqueld_client::MAX_REQUEST_BODY_BYTES as u64,
    )
    .await
}

/// Reads the UTF-8 `what` at `path`, of at most `limit` bytes, on a blocking
/// thread. Only regular files are accepted; the type is checked both before
/// and after opening, and the read itself is capped in case the file grows.
pub(crate) async fn read_text(path: &Path, what: &'static str, limit: u64) -> Result<String> {
    let path = path.to_owned();
    let display_path = path.display().to_string();
    tokio::task::spawn_blocking(move || {
        let shown = path.display();
        let invalid =
            |problem: fmt::Arguments<'_>| CliError::new(ErrorKind::Input, problem.to_string());
        let unreadable =
            |error: io::Error| invalid(format_args!("could not read {what} {shown}: {error}"));
        let regular = |metadata: std::fs::Metadata| {
            if metadata.is_file() {
                Ok(metadata)
            } else {
                Err(invalid(format_args!(
                    "{what} path {shown} is not a regular file"
                )))
            }
        };
        regular(std::fs::metadata(&path).map_err(unreadable)?)?;
        let file = std::fs::File::open(&path).map_err(unreadable)?;
        let metadata = regular(file.metadata().map_err(|error| {
            invalid(format_args!("could not inspect {what} {shown}: {error}"))
        })?)?;
        if metadata.len() > limit {
            return Err(invalid(format_args!(
                "{what} {shown} exceeds the {limit}-byte input limit"
            )));
        }
        let mut bytes = Vec::new();
        file.take(limit + 1)
            .read_to_end(&mut bytes)
            .map_err(unreadable)?;
        if bytes.len() as u64 > limit {
            return Err(invalid(format_args!(
                "{what} {shown} exceeds the input limit"
            )));
        }
        String::from_utf8(bytes).map_err(|error| {
            invalid(format_args!(
                "{what} {shown} is not valid UTF-8: {}",
                error.utf8_error()
            ))
        })
    })
    .await
    .map_err(|error| {
        CliError::new(
            ErrorKind::General,
            format!("could not read {what} {display_path}: {error}"),
        )
    })?
}

/// Extracts the application name from manifest TOML (see [`parse_manifest`]).
pub(crate) fn manifest_name(manifest: &str, path: &Path) -> Result<String> {
    parse_manifest(manifest, path).map(|template| template.name().to_string())
}

/// Validates manifest TOML. Validation failures are an input error against
/// `path`, listing them in structured details.
pub(crate) fn parse_manifest(manifest: &str, path: &Path) -> Result<ValidatedTemplate> {
    piqueld_core::manifest::parse_template_toml(manifest).map_err(|errors| {
        CliError::new(
            ErrorKind::Input,
            format!(
                "manifest {} failed validation with {} error(s)",
                path.display(),
                errors.0.len()
            ),
        )
        .with_details(json!({"errors": errors}))
    })
}

/// How long `retry_transport` waits before its one retry.
const TRANSPORT_RETRY_DELAY: Duration = Duration::from_millis(25);

/// Runs `request`, retrying once after `TRANSPORT_RETRY_DELAY` if it failed at the transport level
/// (e.g. a dropped connection). API errors and successes are returned as is.
pub(crate) async fn retry_transport<T, F, Fut>(
    mut request: F,
) -> std::result::Result<T, ClientError>
where
    F: FnMut() -> Fut,
    Fut: Future<Output = std::result::Result<T, ClientError>>,
{
    let result = request().await;
    if matches!(&result, Err(ClientError::Transport { .. })) {
        wait::pause(TRANSPORT_RETRY_DELAY).await;
        request().await
    } else {
        result
    }
}

/// The user's piqueld configuration directory, holding the profiles and
/// credentials files: `$XDG_CONFIG_HOME/piqueld`, else `$HOME/.config/piqueld`.
pub(crate) fn config_dir() -> Option<PathBuf> {
    std::env::var_os("XDG_CONFIG_HOME")
        .filter(|value| !value.is_empty())
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|home| PathBuf::from(home).join(".config")))
        .map(|root| root.join("piqueld"))
}

/// Whether `value` parses as an application ID (names may also match this shape).
pub(crate) fn looks_like_application_id(value: &str) -> bool {
    piqueld_client::ApplicationId::parse(value).is_ok()
}

/// The current time in Unix milliseconds, like the daemon's timestamps.
pub(crate) fn now_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |now| i64::try_from(now.as_millis()).unwrap_or(i64::MAX))
}

/// Formats a duration in whole seconds when exact, else in milliseconds.
///
/// ```text
/// 30s → "30s"    1500ms → "1500ms"
/// ```
pub(crate) fn format_duration(duration: Duration) -> String {
    if duration.as_millis().is_multiple_of(1000) {
        format!("{}s", duration.as_secs())
    } else {
        format!("{}ms", duration.as_millis())
    }
}

/// The first `shown` of `items` joined with `, `, and how many more there
/// are.
///
/// ```text
/// ["a", "b", "c"], 2 → "a, b and 1 more"    ["a"], 2 → "a"
/// ```
pub(crate) fn join_first(items: &[String], shown: usize) -> String {
    let listed = items.len().min(shown);
    let joined = items[..listed].join(", ");
    match items.len() - listed {
        0 => joined,
        more => format!("{joined} and {more} more"),
    }
}

/// `items` joined with `, `, or `empty` when there are none.
///
/// ```text
/// ["a", "b"] → "a, b"    [] → empty
/// ```
pub(crate) fn join_or<T: fmt::Display>(items: impl IntoIterator<Item = T>, empty: &str) -> String {
    let items = items
        .into_iter()
        .map(|item| item.to_string())
        .collect::<Vec<_>>();
    if items.is_empty() {
        empty.to_owned()
    } else {
        items.join(", ")
    }
}

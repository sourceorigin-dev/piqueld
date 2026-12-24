//! The daemon's own tailnet node. It serves the website over HTTPS with the
//! tailnet-issued certificate, independently of the host's Tailscale daemon.
//!
//! piqueld supervises a dedicated `tailscaled` in userspace-networking mode.
//! It reads the node's state through the `LocalAPI` (see
//! [`piqueld_config::tailscale`]), and runs the `tailscale` CLI to log the node
//! in and change its Serve configuration, which the `LocalAPI` can't do as
//! simply. So both programs must be on `PATH`.

mod control;
mod enrollment;
mod error;
mod node;
mod programs;
mod proxy;
mod whois;

pub use control::{Supervisor, TailnetControl};
pub use enrollment::Enrollment;
pub use error::{CommandError, TailnetError};
pub use node::{Node, NodeListener};
pub use programs::{MissingProgram, ProgramPath};
pub use proxy::ProxyListener;
pub use whois::{LookupTimedOut, TailnetLookup, Whois};

use piqueld_config::{tailscale::LocalApi, unix_socket::UnixSocket};
use piqueld_core::api::TailnetStatus;
use std::{
    convert::Infallible,
    path::{Path, PathBuf},
    process::Stdio,
    time::Duration,
};
use tokio::{
    io::{AsyncBufReadExt, AsyncReadExt, BufReader},
    process::Command,
    sync::watch,
};

/// Bounds `LocalAPI` reads and non-interactive commands, allowing certificate
/// issuance time.
const COMMAND_TIMEOUT: Duration = Duration::from_mins(2);
/// How often a node waiting for its login reports its state.
const LOGIN_POLL: Duration = Duration::from_secs(1);
/// What a node waiting for machine approval needs, after its name.
pub(crate) const MACHINE_APPROVAL: &str =
    "waits for a tailnet admin to approve it in the Tailscale admin console's Machines page.";

/// A line from the Tailscale CLI, daemon or apps container.
pub(crate) enum Diagnostic<'a> {
    /// A pending login belongs only in the operator's login flow.
    Login,
    /// A diagnostic suitable for the daemon log.
    Message(&'a str),
}

impl<'a> From<&'a str> for Diagnostic<'a> {
    fn from(line: &'a str) -> Self {
        if line.contains("https://login.tailscale.com/") {
            Self::Login
        } else {
            Self::Message(line)
        }
    }
}

/// The node's `tailscaled`: read through its `LocalAPI`, and changed with the
/// `tailscale` CLI pointed at the same socket.
struct Tailscaled {
    /// Client of the node's `tailscaled` `LocalAPI`.
    api: LocalApi,
}

impl Tailscaled {
    /// The dedicated node with state in the daemon's data directory.
    fn dedicated(config: &piqueld_config::DaemonConfig) -> Self {
        Self::at(config.server.tailscale_dir().join("tailscaled.sock"))
    }

    /// The `tailscaled` listening on `socket`.
    fn at(socket: PathBuf) -> Self {
        Self {
            api: LocalApi::new(socket, COMMAND_TIMEOUT),
        }
    }

    /// A command that runs `program`, `tailscaled` or `tailscale`, on this
    /// socket. When the socket's path is too long for a socket address, it
    /// runs in the socket's directory, where relative paths then resolve.
    fn command(&self, program: &str) -> Command {
        let mut command = Command::new(program);
        let path = self.api.socket();
        let socket = match (path.parent(), path.file_name()) {
            (Some(directory), Some(name)) if !UnixSocket::fits(path) => {
                command.current_dir(directory);
                Path::new(name)
            }
            _ => path,
        };
        command.arg(format!("--socket={}", socket.display()));
        command
    }

    /// Publishes the node's state on `status` every [`LOGIN_POLL`], with the
    /// URL that logs it in once `tailscaled` has one, until dropped.
    async fn report_login(&self, status: &watch::Sender<TailnetStatus>) -> Infallible {
        let mut ticker = piqueld_core::wait::ticks(LOGIN_POLL);
        loop {
            ticker.tick().await;
            let backend = match self.api.status().await {
                Ok(backend) => backend,
                Err(error) => {
                    log_error!(
                        DEBUG,
                        error,
                        "reading the tailnet node's login state failed"
                    );
                    continue;
                }
            };
            let login_url = Some(backend.auth_url).filter(|url| !url.is_empty());
            let message = if login_url.is_some() {
                "Waiting for a Tailscale login".into()
            } else {
                format!("Tailscale is {}", backend.backend_state)
            };
            if login_url.is_some() && status.borrow().login_url.is_none() {
                tracing::info!(
                    "Tailnet login pending. Open Settings → Connections → Tailscale or run piqueld tailnet-login-url on the host."
                );
            }
            status.send_replace(TailnetStatus {
                enabled: true,
                state: backend.backend_state.clone(),
                login_url,
                message,
                ..TailnetStatus::default()
            });
        }
    }

    /// Runs `tailscale <args>` to completion and returns stdout. Only
    /// `up` may wait indefinitely for interactive approval.
    async fn run(&self, args: &[&str]) -> Result<Vec<u8>, CommandError> {
        let operation = args.first().copied().unwrap_or_default();
        Self::run_command(self.command("tailscale").args(args), operation).await
    }

    /// Runs `command` to completion and returns its standard output; fails with `operation` in the
    /// context if it exits unsuccessfully.
    async fn run_command(command: &mut Command, operation: &str) -> Result<Vec<u8>, CommandError> {
        let output = Self::output(command, operation);
        if operation == "up" {
            output.await
        } else {
            tokio::time::timeout(COMMAND_TIMEOUT, output)
                .await
                .map_err(|source| CommandError::TimedOut {
                    operation: operation.to_owned(),
                    timeout: COMMAND_TIMEOUT,
                    source,
                })?
        }
    }

    /// Dropping this future on timeout or shutdown kills the CLI child.
    async fn output(command: &mut Command, operation: &str) -> Result<Vec<u8>, CommandError> {
        let mut child = command
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .kill_on_drop(true)
            .spawn()
            .map_err(CommandError::Spawn)?;
        let mut stdout = child.stdout.take().ok_or(CommandError::CaptureStdout)?;
        let stderr = child.stderr.take().ok_or(CommandError::CaptureStderr)?;
        let (stdout, stderr) = tokio::try_join!(
            async {
                let mut output = Vec::new();
                stdout.read_to_end(&mut output).await.map(|_| output)
            },
            async {
                let (mut lines, mut output) = (BufReader::new(stderr).lines(), String::new());
                while let Some(line) = lines.next_line().await? {
                    if let Diagnostic::Message(line) = Diagnostic::from(line.trim())
                        && !line.is_empty()
                    {
                        output.push_str(line);
                        output.push('\n');
                    }
                }
                Ok(output)
            },
        )
        .map_err(|source| CommandError::ReadOutput {
            operation: operation.to_owned(),
            source,
        })?;
        let status = child.wait().await.map_err(CommandError::Wait)?;
        if !status.success() {
            return Err(CommandError::Failed {
                operation: operation.to_owned(),
                status,
                stderr: stderr.trim().to_owned(),
            });
        }
        Ok(stdout)
    }

    /// Fetches the certificate for the node's name and returns its expiry.
    /// tailscaled caches it in the node state and renews it before expiry.
    async fn certificate_expiry_ms(&self, dns_name: &str) -> Result<i64, TailnetError> {
        let pem = self
            .api
            .certificate(dns_name)
            .await
            .map_err(TailnetError::Certificate)?;
        let validity = crate::certificate::Validity::of_leaf(&pem)
            .map_err(TailnetError::InvalidCertificate)?;
        Ok(validity.not_after_ms)
    }
}

#[cfg(test)]
mod tests;

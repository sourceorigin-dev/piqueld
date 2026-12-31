//! Changes that finish even when the client that asked for them disconnects,
//! and the error for one that stopped before it finished.
use super::ApiError;
use crate::api::ApplicationError;
use piqueld_core::api::ApiErrorCode;
use tokio::task::JoinError;

/// What a detached change changes, which names it in logs and errors.
#[derive(Clone, Copy, Debug)]
pub(super) enum DetachedChange {
    /// The ACME account.
    Acme,
    /// The webhook or MCP hostname, the dashboard's address, or the public
    /// addresses.
    Addresses,
    /// The build machine.
    BuildMachine,
    /// A DNS provider account.
    DnsProvider,
    /// The GitHub App's push delivery.
    Github,
    /// A stored or generated secret, which the change deletes.
    Secret,
    /// The secret master key, which the change recovers.
    SecretKey,
    /// First-run setup, or a daemon setting.
    Setup,
    /// The tailnet node or the Tailscale Services OAuth client.
    Tailnet,
    /// The telemetry collector.
    TelemetryExport,
    /// The Cloudflare Tunnel.
    Tunnel,
    /// A volume, which the change deletes.
    Volume,
}

impl DetachedChange {
    /// Runs `change` to its end, whether or not the caller waits for it.
    ///
    /// # Errors
    /// The change's error, or a logged 500 when its task panicked or the
    /// daemon stopped it while shutting down.
    pub(super) async fn run<T: Send + 'static>(
        self,
        change: impl Future<Output = Result<T, ApplicationError>> + Send + 'static,
    ) -> Result<T, ApiError> {
        match tokio::spawn(change).await {
            Ok(result) => Ok(result?),
            Err(source) => Err(self.stopped(source)),
        }
    }

    /// Its name, and the code of the error for one that stopped.
    const fn describe(self) -> (&'static str, ApiErrorCode) {
        use ApiErrorCode as Code;
        match self {
            Self::Acme => ("ACME account change", Code::AcmeChangeFailed),
            Self::Addresses => ("address change", Code::AddressesChangeFailed),
            Self::BuildMachine => ("build machine change", Code::BuildMachineChangeFailed),
            Self::DnsProvider => ("DNS provider change", Code::DnsProviderChangeFailed),
            Self::Github => ("GitHub App change", Code::GithubChangeFailed),
            Self::Secret => ("secret deletion", Code::SecretDeletionFailed),
            Self::SecretKey => ("secret key recovery", Code::SecretKeyRecoveryFailed),
            Self::Setup => ("setup change", Code::SetupChangeFailed),
            Self::Tailnet => ("tailnet change", Code::TailnetChangeFailed),
            Self::TelemetryExport => (
                "telemetry collector change",
                Code::TelemetryExportChangeFailed,
            ),
            Self::Tunnel => ("tunnel change", Code::TunnelChangeFailed),
            Self::Volume => ("volume deletion", Code::VolumeDeletionFailed),
        }
    }

    /// Logs that the change's task stopped, and returns the 500 for it.
    fn stopped(self, source: JoinError) -> ApiError {
        let (name, code) = self.describe();
        let subject = match self {
            Self::SecretKey => name.to_owned(),
            _ => format!("the {name}"),
        };
        let error = Stopped { subject, source };
        let message = match self {
            Self::Tunnel => {
                "The tunnel change stopped before it finished. Check the daemon log.".to_owned()
            }
            _ => format!("{error}; see the daemon's log"),
        };
        ApiError::internal(&error, &format!("{name} failed"), code, message)
    }
}

/// A change's task panicked, or the daemon stopped it while shutting down.
#[derive(Debug, thiserror::Error)]
#[error("{subject} stopped before it finished")]
struct Stopped {
    /// The change, such as `the tunnel change`.
    subject: String,
    /// How its task ended.
    source: JoinError,
}

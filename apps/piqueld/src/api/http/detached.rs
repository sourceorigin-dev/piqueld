//! Changes that finish even when the client that asked for them disconnects,
//! and the error for one that stopped before it finished.
use super::{ApiError, ApiState};
use axum::http::StatusCode;
use piqueld_core::api::ApiErrorCode;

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
    /// An environment, which the change reconciles or starts.
    Environment,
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
    /// Runs `change`, which gets `state`, to its end, whether or not the caller
    /// waits for it (see `RunningChange::finish`).
    ///
    /// # Errors
    /// The change's error, a 500 when it panicked, or a 503 without starting it
    /// when piqueld is shutting down.
    pub(super) async fn run<T, E, F>(
        self,
        state: ApiState,
        change: impl FnOnce(ApiState) -> F,
    ) -> Result<T, ApiError>
    where
        T: Send + 'static,
        F: Future<Output = Result<T, E>> + Send + 'static,
        ApiError: From<E>,
    {
        let running = state.begin_change()?;
        let change = Box::pin(change(state));
        let change = async { change.await.map_err(ApiError::from) };
        running
            .finish(self.describe().0, change)
            .await
            .unwrap_or_else(|| Err(self.stopped()))
    }

    /// Its name, and the code of the error for one that stopped.
    const fn describe(self) -> (&'static str, ApiErrorCode) {
        use ApiErrorCode as Code;
        match self {
            Self::Acme => ("ACME account change", Code::AcmeChangeFailed),
            Self::Addresses => ("address change", Code::AddressesChangeFailed),
            Self::BuildMachine => ("build machine change", Code::BuildMachineChangeFailed),
            Self::DnsProvider => ("DNS provider change", Code::DnsProviderChangeFailed),
            Self::Environment => (
                "environment reconciliation",
                Code::EnvironmentReconcileFailed,
            ),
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

    /// The 500 for a change that panicked, which points to the daemon's log.
    fn stopped(self) -> ApiError {
        let (name, code) = self.describe();
        let message = match self {
            Self::Tunnel => {
                "The tunnel change stopped before it finished. Check the daemon log.".to_owned()
            }
            Self::SecretKey => format!("{name} stopped before it finished; see the daemon's log"),
            _ => format!("the {name} stopped before it finished; see the daemon's log"),
        };
        ApiError::new(StatusCode::INTERNAL_SERVER_ERROR, code, message)
    }
}

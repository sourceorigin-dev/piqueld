//! Control-plane status, configuration, and readiness.
pub use piqueld_core::api::{
    BuilderCheck, BuilderStatus, BuiltOn, CertificateStatus, CheckStatus, DependencyStatus,
    DnsProviderStatus, DnsRecordState, DnsRecords, DnsStatus, HostConfiguration, ImageStatus,
    IngressStatus, PrivateIngressStatus, Pruning, PublicIngressStatus, ReadinessStatus,
    RegistryImageStatus, RegistryLoginSource, RouteState, RouteStatus, SavedRegistryLogin, Setting,
    SettingChange, SettingKind, SettingSource, SnapshotLimits, SystemCheck, SystemCheckId,
    SystemChecks, SystemStatus, TailnetStatus, TelemetryDestinationStatus, TelemetryReceiver,
    TelemetryStatus,
};
pub use piqueld_core::registry::{
    MAX_PASSWORD_BYTES, RegistryHost, RegistryLogin, RegistryUsername,
};

use crate::{Client, ClientError, client::EnvelopedCall};

impl Client {
    /// Fetches control-plane status.
    ///
    /// # Errors
    /// Returns [`ClientError`] when transport, decoding, or API response handling fails.
    pub async fn system_status(&self) -> Result<SystemStatus, ClientError> {
        self.generated.system_status().data().await
    }

    /// Checks every DNS provider's credentials and zones now, returning the
    /// updated providers and certificates.
    ///
    /// # Errors
    /// Returns [`ClientError`] when transport, decoding, or API response handling fails.
    pub async fn refresh_dns(&self) -> Result<DnsStatus, ClientError> {
        self.generated.refresh_dns().data().await
    }

    /// Checks the build machine's `BuildKit` daemon and its build registry
    /// now, returning that check. Fails with `builder_not_configured` when the
    /// host builds images itself.
    ///
    /// # Errors
    /// Returns [`ClientError`] when transport, decoding, or API response handling fails.
    pub async fn check_builder(&self) -> Result<BuilderCheck, ClientError> {
        self.generated.check_builder().data().await
    }

    /// Reads the daemon's settings: the host's, and every daemon setting
    /// with its effective value.
    /// # Errors
    /// Returns transport, API or decoding errors.
    pub async fn system_configuration(&self) -> Result<HostConfiguration, ClientError> {
        self.generated.system_configuration().data().await
    }

    /// Sets the daemon setting `key` to `value`, which applies at once.
    /// # Errors
    /// Returns transport, decoding or API errors, including
    /// `setting_unknown`, `setting_configured`, `setting_unavailable` and
    /// `setting_invalid`.
    pub async fn put_setting(
        &self,
        key: &str,
        value: serde_json::Value,
    ) -> Result<Setting, ClientError> {
        self.generated
            .put_setting(key, &SettingChange { value })
            .data()
            .await
    }

    /// Resets the daemon setting `key` to its default, which applies at once.
    /// # Errors
    /// Returns transport, decoding or API errors, including
    /// `setting_unknown` and `setting_configured`.
    pub async fn reset_setting(&self, key: &str) -> Result<Setting, ClientError> {
        self.generated.reset_setting(key).data().await
    }

    /// Lists the registry logins application image pulls send, by host,
    /// without their passwords.
    /// # Errors
    /// Returns transport, API or decoding errors.
    pub async fn registry_logins(&self) -> Result<Vec<SavedRegistryLogin>, ClientError> {
        self.generated.registry_logins().data().await
    }

    /// Sets the login pulls from `host` send, which applies to the next pull.
    /// The host's type keeps the request on that host's path.
    /// # Errors
    /// Returns transport, decoding or API errors, including
    /// `registry_login_configured` and `registry_login_invalid`.
    pub async fn put_registry_login(
        &self,
        host: &RegistryHost,
        login: &RegistryLogin,
    ) -> Result<SavedRegistryLogin, ClientError> {
        self.generated
            .put_registry_login(host.as_str(), login)
            .data()
            .await
    }

    /// Deletes the login pulls from `host` send.
    /// # Errors
    /// Returns transport, decoding or API errors, including not found and
    /// `registry_login_configured`.
    pub async fn delete_registry_login(&self, host: &RegistryHost) -> Result<(), ClientError> {
        self.generated
            .delete_registry_login(host.as_str())
            .data()
            .await
            .map(drop)
    }

    /// Checks the installation's health without changing it.
    /// # Errors
    /// Returns transport, API or decoding errors.
    pub async fn system_checks(&self) -> Result<SystemChecks, ClientError> {
        self.generated.system_checks().data().await
    }

    /// Reads diagnostic readiness, including a structured 503 response.
    /// # Errors
    /// Returns transport or decoding errors.
    pub async fn system_readiness(&self) -> Result<ReadinessStatus, ClientError> {
        match self.generated.system_readiness().await {
            Ok(response) | Err(progenitor_client::Error::ErrorResponse(response)) => {
                Ok(response.into_inner().data)
            }
            Err(error) => Err(ClientError::from_generated(error).await),
        }
    }
}

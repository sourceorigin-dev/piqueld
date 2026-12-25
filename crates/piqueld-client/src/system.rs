//! Control-plane status, configuration, and readiness.
pub use piqueld_core::api::{
    AcmeAccount, AcmeSettings, AcmeSettingsError, AddressCandidate, AddressScope, Addresses,
    AddressesChange, AppsHostname, BackendState, BuildMachine, BuilderCheck, BuilderStatus,
    BuiltOn, CertificateStatus, CheckAction, CheckState, CheckStatus, CloudflareAccount,
    DashboardAddress, DashboardMoveDependency, DashboardMovePlan, DashboardMoveRequest,
    DashboardMoveStarted, DashboardRollback, DatabaseBackup, DependencyStatus, DnsCredentials,
    DnsProviderAccount, DnsProviderKind, DnsProviderName, DnsProviderNameError, DnsProviderRequest,
    DnsProviderStatus, DnsProviders, DnsRecordState, DnsRecords, DnsStatus, FileDnsProvider,
    GithubAppFollowUp, HostConfiguration, HostnameRecords, ImageStatus, IngressStatus,
    InstallMethod, InstalledBuild, McpHostnameRequest, Overview, OvhEndpoint, PendingDashboardMove,
    PrivateIngressStatus, Problem, ProblemKind, Pruning, PublicAddressesRequest, PublicDns,
    PublicDnsPreview, PublicHostnameUse, PublicIngressStatus, PublicTraffic, ReadinessStatus,
    RecordChange, RegistryImageStatus, ReleaseNotes, ReleaseSection, RestoreBackupRequest,
    RouteState, RouteStatus, Setting, SettingApplies, SettingChange, SettingKind, SettingSource,
    SnapshotLimits, SystemCheck, SystemCheckId, SystemChecks, SystemStatus, TailnetHostname,
    TailnetHostnameError, TailnetNodeRequest, TailnetServicesApiStatus, TailnetServicesIntegration,
    TailnetServicesRequest, TailnetStatus, TailnetTag, TailnetTagError, TailscaleCapability,
    TailscaleCapabilityId, TailscaleOverview, TailscaleProgram, TailscaleRequest,
    TelemetryDestinationStatus, TelemetryExport, TelemetryExportRequest, TelemetryReceiver,
    TelemetryStatus, TunnelAccounts, TunnelChange, TunnelOwner, TunnelSource, TunnelState,
    TunnelStatus, UpdateAction, UpdateRun, UpdateRunPhase, UpdateRunState, UpdateStatus,
    WebhookHostnameRequest,
};
pub use piqueld_core::api::{
    HostKey, SshHost, SshHostError, SshHostKey, SshHostKeyError, SshRepository,
    SshRepositoryRequest, SshRepositoryView,
};
pub use piqueld_core::api::{
    RegistryHost, RegistryHostError, RegistryLoginRequest, RegistryLoginView, RegistryPassword,
    RegistryPasswordError, RegistryUsername, RegistryUsernameError,
};
pub use piqueld_core::build_machine::{
    BuildMachinePart, BuildRepository, BuilderEndpoint, RemoteBuild, UnencryptedBuilder,
};

use crate::{
    Client, ClientError,
    client::{EnvelopedCall, GeneratedCall},
};

impl Client {
    /// Gets the gateway mode and connector status.
    ///
    /// # Errors
    /// Returns transport, authorization, decoding or API errors.
    pub async fn tunnel_state(&self) -> Result<TunnelState, ClientError> {
        self.generated.tunnel_state().data().await
    }

    /// Lists the accounts owning zones visible to this Cloudflare provider.
    ///
    /// # Errors
    /// Returns transport, authorization, decoding or API errors.
    pub async fn tunnel_accounts(&self, provider: &str) -> Result<TunnelAccounts, ClientError> {
        self.generated.tunnel_accounts(provider).data().await
    }

    /// Changes the public transport and returns the resulting gateway state.
    ///
    /// # Errors
    /// Returns transport, authorization, decoding or API errors.
    pub async fn change_tunnel(&self, change: &TunnelChange) -> Result<TunnelState, ClientError> {
        self.generated.change_tunnel(change).data().await
    }

    /// Gets the visible inventory, replica observations and active operations.
    ///
    /// # Errors
    /// Returns transport, authorization, decoding or API errors.
    pub async fn overview(&self) -> Result<Overview, ClientError> {
        self.generated.get_overview().data().await
    }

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

    /// Lists read-only DNS providers and stored accounts without credentials.
    ///
    /// # Errors
    /// Returns [`ClientError`] when transport, decoding, or API response handling fails.
    pub async fn dns_providers(&self) -> Result<DnsProviders, ClientError> {
        self.generated.dns_providers().data().await
    }

    /// Creates or changes the stored DNS provider account `name`, which
    /// applies at once. Fails with `dns_provider_check_failed` when the
    /// provider refuses new credentials.
    ///
    /// # Errors
    /// Returns [`ClientError`] when transport, decoding, or API response handling fails.
    pub async fn put_dns_provider(
        &self,
        name: &str,
        request: &DnsProviderRequest,
    ) -> Result<DnsProviderAccount, ClientError> {
        self.generated.put_dns_provider(name, request).data().await
    }

    /// Deletes the stored DNS provider account `name`, which piqueld stops
    /// using at once.
    ///
    /// # Errors
    /// Returns [`ClientError`] when transport, absence, decoding, or API response handling fails.
    pub async fn delete_dns_provider(&self, name: &str) -> Result<(), ClientError> {
        self.generated
            .delete_dns_provider(name)
            .payload()
            .await
            .map(|_| ())
    }

    /// Lists the configuration file's registry logins, then the stored ones
    /// it doesn't pin, never with their passwords.
    ///
    /// # Errors
    /// Returns [`ClientError`] when transport, decoding, or API response handling fails.
    pub async fn registry_logins(&self) -> Result<Vec<RegistryLoginView>, ClientError> {
        self.generated.registry_logins().data().await
    }

    /// Creates or changes the stored login of the registry `host`, which
    /// application image pulls use at once. Fails with
    /// `registry_login_check_failed` when the registry refuses it.
    ///
    /// # Errors
    /// Returns [`ClientError`] when transport, decoding, or API response handling fails.
    pub async fn put_registry_login(
        &self,
        host: &RegistryHost,
        request: &RegistryLoginRequest,
    ) -> Result<RegistryLoginView, ClientError> {
        (self.generated)
            .put_registry_login(host.as_str(), request)
            .data()
            .await
    }

    /// Deletes the stored login of the registry `host`.
    ///
    /// # Errors
    /// Returns [`ClientError`] when transport, absence, decoding, or API response handling fails.
    pub async fn delete_registry_login(&self, host: &RegistryHost) -> Result<(), ClientError> {
        self.generated
            .delete_registry_login(host.as_str())
            .payload()
            .await
            .map(|_| ())
    }

    /// Reports how ready each Tailscale capability is and what to do next,
    /// with the dashboard node and OAuth client behind them.
    ///
    /// # Errors
    /// Returns [`ClientError`] when transport, decoding, or API response handling fails.
    pub async fn tailscale(&self) -> Result<TailscaleOverview, ClientError> {
        self.generated.tailscale().data().await
    }

    /// Connects what `request` names: the OAuth client, checked with
    /// Tailscale, then a dedicated dashboard node, which starts in the
    /// background. Fails, changing nothing, with `integration_pinned` while
    /// the configuration file sets either, or `tailscale_missing`.
    ///
    /// # Errors
    /// Returns [`ClientError`] when transport, decoding, or API response handling fails.
    pub async fn connect_tailscale(
        &self,
        request: &TailscaleRequest,
    ) -> Result<TailscaleOverview, ClientError> {
        self.generated.connect_tailscale(request).data().await
    }

    /// Disconnects the dashboard node and removes the stored OAuth client.
    /// Fails, changing nothing, while the dashboard is in use at the node's
    /// address, and with `not_found` when nothing is connected.
    ///
    /// # Errors
    /// Returns [`ClientError`] when transport, decoding, or API response handling fails.
    pub async fn disconnect_tailscale(&self) -> Result<TailscaleOverview, ClientError> {
        self.generated.disconnect_tailscale().data().await
    }

    /// Reports piqueld's tailnet node: whether it is connected, the URL that
    /// logs it in while it waits for one, and its address once it runs.
    ///
    /// # Errors
    /// Returns [`ClientError`] when transport, decoding, or API response handling fails.
    pub async fn tailnet(&self) -> Result<TailnetStatus, ClientError> {
        self.generated.tailnet().data().await
    }

    /// Connects piqueld's tailnet node by name. It
    /// starts in the background: poll [`Client::tailnet`] for its login URL,
    /// then its address. Fails with `integration_pinned` while the
    /// configuration file sets `[tailscale]`, or `tailscale_missing` if
    /// piqueld cannot run a program the node needs.
    ///
    /// # Errors
    /// Returns [`ClientError`] when transport, decoding, or API response handling fails.
    pub async fn connect_tailnet(
        &self,
        request: &TailnetNodeRequest,
    ) -> Result<TailnetStatus, ClientError> {
        self.generated.connect_tailnet(request).data().await
    }

    /// Disconnects piqueld's tailnet node and stops it. Fails with
    /// `not_found` when it isn't connected, and `integration_pinned` while
    /// the configuration file sets `[tailscale]`.
    ///
    /// # Errors
    /// Returns [`ClientError`] when transport, decoding, or API response handling fails.
    pub async fn disconnect_tailnet(&self) -> Result<TailnetStatus, ClientError> {
        self.generated.disconnect_tailnet().data().await
    }

    /// Reports the Tailscale Services API integration: whether OAuth
    /// credentials are configured, where they come from, and their live health.
    ///
    /// # Errors
    /// Returns [`ClientError`] when transport, decoding, or API response handling fails.
    pub async fn tailnet_services(&self) -> Result<TailnetServicesIntegration, ClientError> {
        self.generated.tailnet_services().data().await
    }

    /// Stores or updates Tailscale Services OAuth credentials, checks them
    /// against Tailscale, and applies them without a restart. Fails with
    /// `tailnet_services_check_failed` when Tailscale refuses them, and
    /// `integration_pinned` while `[ingress.private.services]` is set in the
    /// configuration file.
    ///
    /// # Errors
    /// Returns [`ClientError`] when transport, decoding, or API response handling fails.
    pub async fn put_tailnet_services(
        &self,
        request: &TailnetServicesRequest,
    ) -> Result<TailnetServicesIntegration, ClientError> {
        self.generated.put_tailnet_services(request).data().await
    }

    /// Removes the stored Tailscale Services OAuth credentials at once.
    ///
    /// # Errors
    /// Returns [`ClientError`] when transport, absence, decoding, or API response handling fails.
    pub async fn delete_tailnet_services(&self) -> Result<TailnetServicesIntegration, ClientError> {
        self.generated.delete_tailnet_services().data().await
    }

    /// Lists SSH repositories and their deploy keys, the
    /// configuration file's first, with their public keys and trusted host
    /// keys.
    ///
    /// # Errors
    /// Returns [`ClientError`] when transport, authorization, decoding, or
    /// API response handling fails.
    pub async fn ssh_repositories(&self) -> Result<Vec<SshRepositoryView>, ClientError> {
        self.generated.ssh_repositories().data().await
    }

    /// Saves the repository with optional shared server keys and the
    /// private key it signs in with; without one, the saved key is kept or
    /// a new one generated.
    ///
    /// # Errors
    /// Returns [`ClientError`] when transport, validation, a configuration
    /// file pin, decoding, or API response handling fails.
    pub async fn put_ssh_repository(
        &self,
        host: &SshRepository,
        request: &SshRepositoryRequest,
    ) -> Result<SshRepositoryView, ClientError> {
        self.generated
            .put_ssh_repository(host.as_str(), request)
            .data()
            .await
    }

    /// Removes the saved repository key.
    ///
    /// # Errors
    /// Returns [`ClientError`] when transport, absence, or API response
    /// handling fails.
    pub async fn delete_ssh_repository(&self, host: &SshRepository) -> Result<(), ClientError> {
        self.generated
            .delete_ssh_repository(host.as_str())
            .payload()
            .await
            .map(|_| ())
    }

    /// The keys `host` presents now, with their fingerprints, without
    /// trusting them.
    ///
    /// # Errors
    /// Returns [`ClientError`] when transport, an unreachable host, or API
    /// response handling fails.
    pub async fn scan_ssh_host(&self, host: &SshHost) -> Result<Vec<HostKey>, ClientError> {
        self.generated.scan_ssh_host(host.as_str()).data().await
    }

    /// Checks the repository with its own deploy key.
    ///
    /// # Errors
    /// Returns the transport, authorization or Git failure.
    pub async fn check_ssh_repository(
        &self,
        repository: &SshRepository,
    ) -> Result<(), ClientError> {
        self.generated
            .check_ssh_repository(repository.as_str())
            .payload()
            .await
            .map(|_| ())
    }

    /// Reports the collector, its source, availability and whether headers
    /// are set.
    ///
    /// # Errors
    /// Returns [`ClientError`] when transport, authorization, or API
    /// response handling fails.
    pub async fn telemetry_export(&self) -> Result<TelemetryExport, ClientError> {
        self.generated.telemetry_export().data().await
    }

    /// Saves the collector after a test export to it succeeds, and exports
    /// there at once. Fails with `telemetry_export_check_failed` when the
    /// collector refuses the test, and `integration_pinned` while
    /// `[telemetry] endpoint` is set in the configuration file.
    ///
    /// # Errors
    /// Returns [`ClientError`] when transport, decoding, or API response handling fails.
    pub async fn put_telemetry_export(
        &self,
        request: &TelemetryExportRequest,
    ) -> Result<TelemetryExport, ClientError> {
        self.generated.put_telemetry_export(request).data().await
    }

    /// Removes the saved collector and stops exporting to it.
    ///
    /// # Errors
    /// Returns [`ClientError`] when transport, absence, decoding, or API response handling fails.
    pub async fn delete_telemetry_export(&self) -> Result<TelemetryExport, ClientError> {
        self.generated.delete_telemetry_export().data().await
    }

    /// Sends one test log record to the collector in use.
    ///
    /// # Errors
    /// Returns [`ClientError`] when there is no collector, it refuses the
    /// record, or transport or API response handling fails.
    pub async fn test_telemetry_export(&self) -> Result<TelemetryExport, ClientError> {
        self.generated.test_telemetry_export().data().await
    }

    /// Reports the addresses piqueld serves itself at: the dashboard's
    /// origin, the public MCP hostname and the webhook hostname, each with
    /// where it comes from, and how public traffic reaches piqueld.
    ///
    /// # Errors
    /// Returns [`ClientError`] when transport, authorization, or API
    /// response handling fails.
    pub async fn addresses(&self) -> Result<Addresses, ClientError> {
        self.generated.addresses().data().await
    }

    /// Serves the MCP endpoint at `request.hostname` once piqueld restarts,
    /// which it does when the hostname changes.
    ///
    /// # Errors
    /// Returns [`ClientError`] when transport, authorization, or API
    /// response handling fails, such as a pinned or conflicting hostname.
    pub async fn set_mcp_hostname(
        &self,
        request: &McpHostnameRequest,
    ) -> Result<AddressesChange, ClientError> {
        self.generated.set_mcp_hostname(request).data().await
    }

    /// Stops serving the MCP endpoint on a public hostname once piqueld
    /// restarts, which it does when one was set.
    ///
    /// # Errors
    /// Returns [`ClientError`] when transport, authorization, or API
    /// response handling fails, such as a pinned hostname.
    pub async fn remove_mcp_hostname(&self) -> Result<AddressesChange, ClientError> {
        self.generated.remove_mcp_hostname().data().await
    }

    /// Receives GitHub webhook deliveries on `request.hostname` once piqueld
    /// restarts, which it does when the hostname changes.
    ///
    /// # Errors
    /// Returns [`ClientError`] when transport, authorization, or API
    /// response handling fails, such as a pinned or conflicting hostname.
    pub async fn set_webhook_hostname(
        &self,
        request: &WebhookHostnameRequest,
    ) -> Result<AddressesChange, ClientError> {
        self.generated.set_webhook_hostname(request).data().await
    }

    /// Checks `request.hostname` as [`Self::set_webhook_hostname`] would,
    /// and returns the change it would make, saving nothing.
    ///
    /// # Errors
    /// Returns [`ClientError`] when transport, authorization, or API
    /// response handling fails, such as a pinned or conflicting hostname.
    pub async fn check_webhook_hostname(
        &self,
        request: &WebhookHostnameRequest,
    ) -> Result<AddressesChange, ClientError> {
        self.generated.check_webhook_hostname(request).data().await
    }

    /// Stops receiving GitHub webhook deliveries on a public hostname once
    /// piqueld restarts, which it does when one was set.
    ///
    /// # Errors
    /// Returns [`ClientError`] when transport, authorization, or API
    /// response handling fails, such as a pinned hostname.
    pub async fn remove_webhook_hostname(&self) -> Result<AddressesChange, ClientError> {
        self.generated.remove_webhook_hostname().data().await
    }

    /// This server's public addresses, where they come from, and the
    /// addresses piqueld suggests.
    ///
    /// # Errors
    /// Returns [`ClientError`] when transport, authorization, or API
    /// response handling fails.
    pub async fn public_dns(&self) -> Result<PublicDns, ClientError> {
        self.generated.public_dns().data().await
    }

    /// Saves `request.addresses` as this server's public addresses, which
    /// direct public routes' managed records point at from the next DNS pass.
    ///
    /// # Errors
    /// Returns [`ClientError`] when transport, authorization, or API
    /// response handling fails, such as pinned addresses.
    pub async fn set_public_addresses(
        &self,
        request: &PublicAddressesRequest,
    ) -> Result<PublicDns, ClientError> {
        self.generated.set_public_addresses(request).data().await
    }

    /// Forgets the saved public addresses, so none apply.
    ///
    /// # Errors
    /// Returns [`ClientError`] when transport, authorization, or API
    /// response handling fails, such as pinned addresses.
    pub async fn reset_public_addresses(&self) -> Result<PublicDns, ClientError> {
        self.generated.reset_public_addresses().data().await
    }

    /// Previews what saving `request.addresses` changes in each public
    /// hostname's DNS records, writing nothing.
    ///
    /// # Errors
    /// Returns [`ClientError`] when transport, authorization, or API
    /// response handling fails.
    pub async fn check_public_addresses(
        &self,
        request: &PublicAddressesRequest,
    ) -> Result<PublicDnsPreview, ClientError> {
        self.generated.check_public_addresses(request).data().await
    }

    /// Reports the ACME account DNS-01 certificates are ordered with.
    ///
    /// # Errors
    /// Returns [`ClientError`] when transport, authorization, or API
    /// response handling fails.
    pub async fn acme_account(&self) -> Result<AcmeAccount, ClientError> {
        self.generated.acme_account().data().await
    }

    /// Saves the ACME account settings, which the daemon first opens with
    /// the certificate authority when they change the account in effect.
    ///
    /// # Errors
    /// Returns [`ClientError`] when transport, authorization, or API
    /// response handling fails, such as `acme_check_failed` when the
    /// certificate authority refuses the account or a pinned field.
    pub async fn set_acme_account(
        &self,
        settings: &AcmeSettings,
    ) -> Result<AcmeAccount, ClientError> {
        self.generated.set_acme_account(settings).data().await
    }

    /// Forgets the saved ACME account settings, so the configuration file's
    /// and the defaults apply.
    ///
    /// # Errors
    /// Returns [`ClientError`] when transport, authorization, or API
    /// response handling fails, such as `acme_check_failed`.
    pub async fn reset_acme_account(&self) -> Result<AcmeAccount, ClientError> {
        self.generated.reset_acme_account().data().await
    }

    /// Checks moving the dashboard to `request.address` as
    /// [`Self::move_dashboard`] would, and says what the move involves,
    /// saving nothing.
    ///
    /// # Errors
    /// Returns [`ClientError`] when transport, authorization, or API
    /// response handling fails, such as a pinned or unready address.
    pub async fn check_dashboard_move(
        &self,
        request: &DashboardMoveRequest,
    ) -> Result<DashboardMovePlan, ClientError> {
        self.generated.check_dashboard_move(request).data().await
    }

    /// Moves the dashboard to `request.address` and restarts piqueld there.
    /// Returns an enrollment link that adds a passkey to the caller's account
    /// there.
    ///
    /// # Errors
    /// Returns [`ClientError`] when transport, authorization, or API
    /// response handling fails, such as a stale passkey sign-in.
    pub async fn move_dashboard(
        &self,
        request: &DashboardMoveRequest,
    ) -> Result<DashboardMoveStarted, ClientError> {
        self.generated.move_dashboard(request).data().await
    }

    /// Rolls back the pending dashboard move: restores the address the
    /// dashboard had, and restarts piqueld there unless the configuration
    /// file sets the address. Served only over the Unix socket, to the host
    /// operator sending no credential.
    ///
    /// # Errors
    /// Returns [`ClientError`] when transport, authorization, or API
    /// response handling fails, such as when no move is pending.
    pub async fn roll_back_dashboard_move(&self) -> Result<DashboardRollback, ClientError> {
        self.generated.roll_back_dashboard_move().data().await
    }

    /// Reports the build machine images build on: where it is set, its
    /// `BuildKit` daemon and image repository, and its latest check.
    ///
    /// # Errors
    /// Returns [`ClientError`] when transport, decoding, or API response handling fails.
    pub async fn build_machine(&self) -> Result<BuildMachine, ClientError> {
        self.generated.build_machine().data().await
    }

    /// Connects the build machine `remote`, or replaces the one connected,
    /// once its `BuildKit` daemon and build registry answer. Fails with
    /// `build_machine_check_failed` when one doesn't, and
    /// `integration_pinned` while `[build] builder` and `repository` are set
    /// in the configuration file.
    ///
    /// # Errors
    /// Returns [`ClientError`] when transport, decoding, or API response handling fails.
    pub async fn put_build_machine(
        &self,
        remote: &RemoteBuild,
    ) -> Result<BuildMachine, ClientError> {
        self.generated.put_build_machine(remote).data().await
    }

    /// Disconnects the build machine connected through the API, so images
    /// build on this host's Docker Engine unless the configuration file
    /// pins one.
    ///
    /// # Errors
    /// Returns [`ClientError`] when transport, absence, decoding, or API response handling fails.
    pub async fn delete_build_machine(&self) -> Result<BuildMachine, ClientError> {
        self.generated.delete_build_machine().data().await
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

    /// Reads the release channel the installation follows, and whether it
    /// has a newer build, as of the daemon's last check.
    ///
    /// # Errors
    /// Returns [`ClientError`] when transport, decoding, or API response handling fails.
    pub async fn update_status(&self) -> Result<UpdateStatus, ClientError> {
        self.generated.update_status().data().await
    }

    /// Checks the release channel for a newer build now.
    ///
    /// # Errors
    /// Returns [`ClientError`] when transport, decoding, or API response handling fails.
    pub async fn check_for_updates(&self) -> Result<UpdateStatus, ClientError> {
        self.generated.check_for_updates().data().await
    }

    /// Asks the updater to install the channel's newer build, which restarts
    /// the daemon. Fails with `update_unavailable` when there is no newer
    /// build, or when neither the install script nor NixOS's managed updates
    /// set piqueld up, and with `update_running` while an update or rollback
    /// runs.
    ///
    /// # Errors
    /// Returns [`ClientError`] when transport, decoding, or API response handling fails.
    pub async fn apply_update(&self) -> Result<UpdateStatus, ClientError> {
        self.generated.apply_update().data().await
    }

    /// Asks the updater to return to the previous build, which restarts the
    /// daemon.
    ///
    /// # Errors
    /// Returns [`ClientError`] when transport, decoding, or API response handling fails.
    pub async fn rollback_update(&self) -> Result<UpdateStatus, ClientError> {
        self.generated.rollback_update().data().await
    }

    /// Asks the updater to restore the pre-migration backup `backup`, which
    /// restarts the daemon. Fails with `update_unavailable` for a backup the
    /// status doesn't list.
    ///
    /// # Errors
    /// Returns [`ClientError`] when transport, decoding, or API response handling fails.
    pub async fn restore_backup(&self, backup: &str) -> Result<UpdateStatus, ClientError> {
        self.generated
            .restore_backup(&RestoreBackupRequest {
                backup: backup.to_owned(),
            })
            .data()
            .await
    }

    /// Reads the daemon's settings: the host's, and every daemon setting
    /// with its effective value.
    /// # Errors
    /// Returns transport, API or decoding errors.
    pub async fn system_configuration(&self) -> Result<HostConfiguration, ClientError> {
        self.generated.system_configuration().data().await
    }

    /// Lists every daemon setting with its effective value, which needs
    /// `system:read` or `settings:manage`. Reads them from
    /// [`Self::system_configuration`], which needs `system:read`, on a
    /// daemon too old to list them alone.
    /// # Errors
    /// Returns transport, API or decoding errors.
    pub async fn settings(&self) -> Result<Vec<Setting>, ClientError> {
        match self.generated.settings().data().await {
            Err(error) if error.is_not_found() => Ok(self.system_configuration().await?.settings),
            listed => listed,
        }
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

//! Installation checks for `GET /api/v1/system/checks`: each inspects the
//! live installation read-only and suggests a next step when it is not as
//! expected. Checks owned by other parts of the daemon live with them, such
//! as [`crate::ingress::Ingress::docker_check`].

use super::{ApplicationError, ApplicationService, addresses::PublicHostname};
use crate::{backup::Backups, ingress::Ingress};
use piqueld_core::ErrorChain as _;
use piqueld_core::api::{
    CheckAction, CheckState, PublicIngressStatus, SettingSource, SystemCheck, SystemCheckId,
    SystemChecks, TailnetStatus,
};
use piqueld_core::build_machine::WhenUnavailable;
use piqueld_core::github::GithubPush;
use piqueld_core::tailnet::BackendState;
use std::{os::unix::fs::MetadataExt, path::PathBuf, time::Duration};

/// Longest a check that talks to the network or Docker may take.
const CHECK_TIMEOUT: Duration = Duration::from_secs(5);

/// Effective settings the checks inspect, captured at startup once the
/// tailnet node may have filled `auth.public_url`.
pub(super) struct CheckSettings {
    /// Public URL of the daemon, from `auth.public_url`.
    public_url: String,
    /// Directory of the daemon's runtime files, from `server.runtime_dir`.
    runtime_dir: PathBuf,
    /// The data directory's backups.
    backups: Backups,
}

impl From<&piqueld_config::DaemonConfig> for CheckSettings {
    fn from(config: &piqueld_config::DaemonConfig) -> Self {
        Self {
            public_url: config.public_url().into_owned(),
            runtime_dir: config.server.runtime_dir.clone(),
            backups: Backups::new(&config.server.data_dir),
        }
    }
}

impl CheckSettings {
    /// Names the latest backup the daemon took before migrating its
    /// database. Those stay on the same disk, and piqueld takes no other
    /// backups yet, so their freshness is not checked.
    fn backups_check(&self) -> SystemCheck {
        let latest = match self.backups.latest_before_migration() {
            Ok(Some((path, backup))) => format!(
                "the latest backup before an upgrade is {}, of schema {}, taken {}",
                path.display(),
                backup.schema_version,
                piqueld_core::observability::UtcTime(backup.created_at_ms).rfc3339()
            ),
            Ok(None) => "no upgrade has migrated the database yet".to_owned(),
            Err(error) => format!(
                "could not list the backups taken before upgrades: {}",
                error.chain()
            ),
        };
        SystemCheck::new(
            SystemCheckId::Backups,
            CheckState::Unconfigured,
            format!("piqueld only backs up its data directory on the same disk before an upgrade, so freshness is not checked; {latest}"),
        )
        .next_step("Copy the data directory, including secrets.key, off the host with your own tooling.")
    }

    /// Checks that the website origin is HTTPS and answers piqueld's
    /// liveness probe with a trusted certificate. Reaching it from the
    /// daemon's host does not prove browsers elsewhere can, nor the reverse.
    async fn public_url_check(&self) -> SystemCheck {
        let check =
            |status, message: String| SystemCheck::new(SystemCheckId::PublicUrl, status, message);
        let mut health = match piqueld_config::AuthConfig::validate_origin(&self.public_url) {
            Ok(url) => url,
            Err(error) => {
                return check(
                    CheckState::Blocked,
                    format!("auth.public_url is invalid: {error}"),
                )
                .next_step("Set auth.public_url to an HTTPS origin.")
                .action(Self::public_url_action());
            }
        };
        let origin = health.origin().ascii_serialization();
        if health.scheme() != "https" {
            return check(
                CheckState::Degraded,
                format!("{origin} is a local development origin: passkeys work only in a browser on this host"),
            )
            .next_step("Set auth.public_url to an HTTPS origin, or enable [tailscale].")
            .action(Self::public_url_action());
        }
        health.set_path("/health");
        let probe = reqwest::Client::builder()
            .timeout(CHECK_TIMEOUT)
            .redirect(reqwest::redirect::Policy::none())
            .no_proxy()
            .build()
            .map(|client| client.get(health.clone()).send());
        let response = match probe {
            Ok(request) => request.await,
            Err(error) => {
                return check(
                    CheckState::Blocked,
                    format!("could not create an HTTPS client: {error}"),
                );
            }
        };
        match response {
            Ok(response) => {
                let status = response.status();
                if status.is_success() && Self::is_liveness(response).await {
                    check(
                        CheckState::Ready,
                        format!("{origin} answers from this host with a trusted certificate; browsers elsewhere also need DNS and network access to it"),
                    )
                } else {
                    check(
                        CheckState::Degraded,
                        format!("{health} answered {status} without piqueld's liveness response"),
                    )
                    .next_step("Point auth.public_url's host at this daemon, or forward its requests to piqueld.")
                }
            }
            Err(error) if Self::untrusted_certificate(&error) => check(
                CheckState::Blocked,
                format!("{origin} serves a certificate this host does not trust: {}", Self::causes(&error)),
            )
            .next_step("Serve a certificate from a publicly trusted CA for this hostname; browsers reject it too."),
            Err(error) => check(
                CheckState::Degraded,
                format!("{origin} is not reachable from this host: {}", Self::causes(&error)),
            )
            .next_step("Check its DNS records and firewall. Browsers may still reach it when this host cannot, such as without NAT hairpinning."),
        }
    }

    /// What the public URL check's next steps change: `auth.public_url`.
    fn public_url_action() -> CheckAction {
        CheckAction::configure("auth.public_url")
    }

    /// Whether `response` carries piqueld's liveness body, `{"status":"ok"}`.
    /// At most 1 KiB is read, so another site's page cannot stall the check.
    async fn is_liveness(mut response: reqwest::Response) -> bool {
        let mut body = Vec::new();
        loop {
            match response.chunk().await {
                Ok(Some(chunk)) if body.len() + chunk.len() <= 1024 => {
                    body.extend_from_slice(&chunk);
                }
                Ok(None) => break,
                Ok(Some(_)) | Err(_) => return false,
            }
        }
        serde_json::from_slice::<serde_json::Value>(&body)
            .is_ok_and(|body| body == serde_json::json!({"status": "ok"}))
    }

    /// Whether a request failed because rustls rejected the server's
    /// certificate or its revocation list, or got no certificate. The walk
    /// opens each [`std::io::Error`] in `error`'s causes to the error it
    /// wraps, where the TLS stack leaves rustls's error.
    fn untrusted_certificate(error: &reqwest::Error) -> bool {
        std::iter::successors(
            Some(error as &(dyn std::error::Error + 'static)),
            |error| match error
                .downcast_ref::<std::io::Error>()
                .and_then(std::io::Error::get_ref)
            {
                Some(wrapped) => Some(wrapped as _),
                None => error.source(),
            },
        )
        .any(|cause| {
            matches!(
                cause.downcast_ref::<rustls::Error>(),
                Some(
                    rustls::Error::InvalidCertificate(_)
                        | rustls::Error::InvalidCertRevocationList(_)
                        | rustls::Error::NoCertificatesPresented
                )
            )
        })
    }

    /// The error and its causes, as one line.
    fn causes(error: &(dyn std::error::Error + 'static)) -> String {
        std::iter::successors(Some(error), |error| error.source())
            .map(ToString::to_string)
            .collect::<Vec<_>>()
            .join(": ")
    }

    /// Checks the runtime directory as startup does, and that the API socket
    /// in it is `0660` with the daemon's group, so group members can connect.
    async fn runtime_check(&self) -> SystemCheck {
        let check = |status, message: String| {
            SystemCheck::new(SystemCheckId::RuntimeDirectory, status, message)
        };
        let directory = self.runtime_dir.display();
        if let Err(error) =
            piqueld_config::directories::validate_runtime_dir(&self.runtime_dir).await
        {
            return check(CheckState::Blocked, format!("{directory}: {error}")).next_step(
                "Give the runtime directory the daemon's owner and group with mode 0750, as systemd's RuntimeDirectory= does.",
            );
        }
        let socket = self
            .runtime_dir
            .join(piqueld_config::runtime_dir::SOCKET_NAME);
        let group = rustix::process::getegid().as_raw();
        match tokio::fs::symlink_metadata(&socket).await {
            Ok(metadata) if metadata.mode() & 0o7777 == 0o660 && metadata.gid() == group => check(
                CheckState::Ready,
                format!(
                    "{} is mode 0660 with the daemon's group (GID {group}); add users to that group to let them connect",
                    socket.display()
                ),
            ),
            Ok(metadata) => check(
                CheckState::Blocked,
                format!(
                    "{} has mode {:04o} and GID {}, not 0660 and the daemon's GID {group}",
                    socket.display(),
                    metadata.mode() & 0o7777,
                    metadata.gid()
                ),
            )
            .next_step(
                "Restart piqueld, which recreates the socket; nothing else should change it.",
            )
            .action(CheckAction::Restart),
            Err(error) => check(
                CheckState::Blocked,
                format!("could not inspect {}: {error}", socket.display()),
            )
            .next_step(
                "Restart piqueld, which recreates the socket; nothing else should remove it.",
            )
            .action(CheckAction::Restart),
        }
    }
}

impl ApplicationService {
    /// Runs every installation check concurrently, each bounded by
    /// [`CHECK_TIMEOUT`] where it talks to the network or Docker. Their
    /// order is stable.
    ///
    /// # Errors
    /// Returns [`ApplicationError::ConfigurationUnavailable`] when the
    /// service was built without daemon configuration.
    pub async fn system_checks(&self) -> Result<SystemChecks, ApplicationError> {
        let settings = &self.configuration()?.checks;
        let ingress = self.ingress.as_deref();
        let (public_url, docker, ports, gateway, dns, certificates, github, secret_key, runtime) = tokio::join!(
            settings.public_url_check(),
            Self::ingress_check(SystemCheckId::Docker, ingress.map(Ingress::docker_check)),
            Self::ingress_check(
                SystemCheckId::IngressPorts,
                ingress.map(Ingress::ports_check)
            ),
            self.gateway_check(),
            self.dns_check(),
            self.certificates_check(),
            self.github_check(),
            self.store.secret_key_check(),
            settings.runtime_check(),
        );
        Ok(SystemChecks {
            checks: vec![
                public_url,
                self.tailnet_check(),
                docker,
                ports,
                secret_key,
                runtime,
                settings.backups_check(),
            ],
            features: vec![
                gateway,
                dns,
                certificates,
                github,
                self.webhook_check(),
                self.builder_check(),
                self.telemetry_check(),
                self.push_check(),
            ],
        })
    }

    /// Reports the tailnet node's login and certificate from its latest
    /// status, and whether `auth.public_url` is its origin. A node still
    /// starting is pending.
    pub(super) fn tailnet_check(&self) -> SystemCheck {
        let status = self.tailnet_status();
        let check = |state, message: &str| SystemCheck::new(SystemCheckId::Tailnet, state, message);
        let TailnetStatus {
            enabled,
            healthy,
            public_url_matches,
            ..
        } = status;
        match (enabled, healthy, public_url_matches) {
            (false, ..) => check(CheckState::Unconfigured, "no tailnet node is connected"),
            (true, false, _)
                if status.state == BackendState::Failed && status.missing_program.is_some() =>
            {
                check(CheckState::Blocked, &status.message)
            }
            (true, false, _)
                if matches!(status.state, BackendState::NoState | BackendState::Starting) =>
            {
                check(CheckState::Pending, &status.message)
            }
            (true, false, _) => check(CheckState::Blocked, &status.message).next_step(
                "Log the node in and make sure HTTPS certificates are enabled for the tailnet; daemon logs have details.",
            ),
            (true, true, false) => {
                let step = if status.source == SettingSource::Configured {
                    "Unset auth.public_url to use the node's origin, or keep it if passkeys belong to another origin.".to_owned()
                } else {
                    let origin = status.url.as_deref().unwrap_or("the node's HTTPS origin");
                    format!(
                        "Set auth.public_url to {origin} and restart to sign in on the tailnet, or keep it if passkeys belong to another origin."
                    )
                };
                check(CheckState::Degraded, &status.message)
                    .next_step(&step)
                    .action(CheckSettings::public_url_action())
            }
            (true, true, true) => check(
                CheckState::Ready,
                &format!(
                    "{} is logged in and serves auth.public_url",
                    status.dns_name.as_deref().unwrap_or("the node")
                ),
            ),
        }
    }

    /// Reports whether the managed gateway serves routes: unconfigured
    /// while `ingress.public` and `ingress.private` are unset, disabled once
    /// either is set off and neither on, each
    /// only while the gateway stopped or has not run yet, pending while a
    /// listener or tunnel switch applies, degraded while the gateway, its
    /// tunnel or the private listener fails.
    async fn gateway_check(&self) -> SystemCheck {
        let check = |state, message: &str| SystemCheck::new(SystemCheckId::Ingress, state, message);
        let details =
            "The ingress status on the Daemon status page and the daemon logs have details.";
        let ingress = self.ingress_status().await;
        let saved = self.store.settings().ingress;
        if let Some(gateway) = &self.ingress {
            if saved.serves() != ingress.enabled
                || saved.public != (ingress.public != PublicIngressStatus::Off)
                || saved.private != ingress.private.enabled
            {
                return check(
                    CheckState::Pending,
                    "the gateway is applying a change to its listeners",
                );
            }
            if !ingress.enabled && !ingress.healthy && gateway.reconciled() {
                return check(CheckState::Degraded, &ingress.message).next_step(details);
            }
        }
        if !ingress.enabled {
            let unset = self.store.setting_views().into_iter().all(|setting| {
                ![super::setup::PUBLIC, super::setup::PRIVATE].contains(&setting.key.as_str())
                    || setting.source == SettingSource::Default
            });
            return if unset {
                check(
                    CheckState::Unconfigured,
                    "public and private traffic are off, as they are by default, so piqueld serves no route",
                )
            } else {
                check(
                    CheckState::Disabled,
                    "public and private traffic are turned off, so piqueld serves no route",
                )
            };
        }
        if !ingress.healthy {
            return check(CheckState::Degraded, &ingress.message).next_step(details);
        }
        if self
            .ingress
            .as_ref()
            .is_some_and(|gateway| !gateway.is_converged())
        {
            return check(
                CheckState::Pending,
                "the gateway is applying a change to how routes arrive",
            );
        }
        if let PublicIngressStatus::Tunnel {
            connected: false,
            message,
            ..
        } = &ingress.public
        {
            return check(CheckState::Degraded, message).next_step(details);
        }
        if !ingress.private.healthy {
            return check(
                CheckState::Degraded,
                &format!("private routes: {}", ingress.private.message),
            )
            .next_step(details);
        }
        check(CheckState::Ready, "the managed gateway serves routes")
    }

    /// Reports the DNS providers' latest zone discovery: unconfigured
    /// without a provider, pending while saved ones wait for Swarm or one has
    /// no zone yet, degraded while one fails.
    async fn dns_check(&self) -> SystemCheck {
        let check = |state, message: String| SystemCheck::new(SystemCheckId::Dns, state, message);
        let providers = match &self.ingress {
            Some(ingress) => ingress.dns_status().await.providers,
            None => Vec::new(),
        };
        if providers.iter().all(|provider| provider.name.is_none()) {
            let saved = match self.store.dns_provider_credentials().await {
                Ok(saved) => saved,
                Err(error) => return check(CheckState::Degraded, error.chain()),
            };
            if !saved.is_empty() {
                return check(
                    CheckState::Pending,
                    format!(
                        "{} saved DNS provider(s) aren't loaded yet; piqueld loads them once Docker Swarm is ready",
                        saved.len()
                    ),
                )
                .next_step("If Docker Swarm is ready and this stays, restart piqueld to load them.")
                .action(CheckAction::Restart);
            }
            if providers.is_empty() {
                return check(
                    CheckState::Unconfigured,
                    "no DNS provider is set up, so routes' DNS records and certificates come from elsewhere".to_owned(),
                );
            }
        }
        let describe = |provider: &&piqueld_core::api::DnsProviderStatus| {
            let name = provider
                .name
                .as_ref()
                .map_or(provider.kind.as_str(), |name| name.as_str());
            format!("{name}: {}", provider.message)
        };
        let failing = providers
            .iter()
            .filter(|provider| !provider.healthy)
            .map(|provider| describe(&provider))
            .collect::<Vec<_>>();
        let waiting = providers
            .iter()
            .filter(|provider| provider.healthy && provider.zones.is_empty())
            .map(|provider| describe(&provider))
            .collect::<Vec<_>>();
        let refresh = CheckAction::Command {
            command: "piquelctl dns refresh".to_owned(),
        };
        if !failing.is_empty() {
            return check(CheckState::Degraded, failing.join("; "))
                .next_step(
                    "Fix the provider's credentials or zones, then run `piquelctl dns refresh`.",
                )
                .action(refresh);
        }
        if !waiting.is_empty() {
            return check(CheckState::Pending, waiting.join("; "))
                .next_step(
                    "Wait for discovery, or run `piquelctl dns refresh`; if it still finds none, give the credentials access to a zone.",
                )
                .action(refresh);
        }
        check(
            CheckState::Ready,
            match providers.len() {
                1 => "the DNS provider answered with its zones".to_owned(),
                count => format!("all {count} DNS providers answered with their zones"),
            },
        )
    }

    /// Reports the ACME account DNS-01 certificates are ordered with:
    /// disabled without managed ingress or while the gateway serves no
    /// traffic, degraded while any certificate's latest order or renewal
    /// failed, disabled while the configuration file pins no contact email,
    /// and unconfigured without one.
    async fn certificates_check(&self) -> SystemCheck {
        let check =
            |state, message: String| SystemCheck::new(SystemCheckId::Certificates, state, message);
        if self.ingress.is_none() {
            return check(
                CheckState::Disabled,
                "ingress is not managed by this daemon".to_owned(),
            );
        }
        if !self.store.settings().ingress.serves() {
            return check(
                CheckState::Disabled,
                "public and private traffic are off, so piqueld orders no certificate".to_owned(),
            );
        }
        let account = match self.acme().await {
            Ok(account) => account,
            Err(error) => return check(CheckState::Degraded, error.chain()),
        };
        if account.failing > 0 {
            return check(
                CheckState::Degraded,
                format!(
                    "{} of {} DNS-01 certificates failed their latest order or renewal",
                    account.failing, account.certificates
                ),
            )
            .next_step("Daemon status and `piquelctl status` say why each failed; fix its DNS provider or the ACME account, and piqueld retries it.");
        }
        if account.email.is_none() && account.email_source == SettingSource::Configured {
            return check(
                CheckState::Disabled,
                "the configuration file pins the ACME account to no contact email".to_owned(),
            );
        }
        if account.email.is_none() {
            return check(
                CheckState::Unconfigured,
                format!(
                    "the ACME account at {} has no contact email, so the certificate authority can't send expiry or policy notices",
                    account.directory
                ),
            )
            .next_step("Set one with `piquelctl dns acme set --email`, or on the Certificate authority card in Settings.")
            .action(CheckAction::configure("ingress.acme.email"));
        }
        check(
            CheckState::Ready,
            format!(
                "the ACME account at {} has a contact email, and no DNS-01 certificate fails",
                account.directory
            ),
        )
    }

    /// Reports the GitHub App and how far its push delivery got:
    /// unconfigured without an app, degraded while it reports pushes that no
    /// webhook hostname receives, pending until the first delivery arrives.
    async fn github_check(&self) -> SystemCheck {
        let check =
            |state, message: String| SystemCheck::new(SystemCheckId::GithubApp, state, message);
        let status = match self.github().await {
            Ok(status) => status,
            Err(error) => return check(CheckState::Degraded, error.chain()),
        };
        let (Some(app), Some(push)) = (&status.app, status.push()) else {
            return check(
                CheckState::Unconfigured,
                "no GitHub App is connected, so piqueld reads private GitHub repositories only over SSH".to_owned(),
            )
            .next_step(
                "Connect one with `piquelctl github connect`, or on the GitHub card in Settings.",
            );
        };
        let found = format!("{}: {}", app.name, push.summary());
        match push {
            GithubPush::Off | GithubPush::Receiving(_) => check(CheckState::Ready, found),
            GithubPush::NoHostname => check(CheckState::Degraded, found)
                .next_step("Set a webhook hostname with `piquelctl addresses set-webhook`, or turn push delivery off with `piquelctl github webhook disable`.")
                .action(CheckAction::configure(PublicHostname::Webhooks.setting())),
            GithubPush::Waiting => check(CheckState::Pending, found)
                .next_step("Run `piquelctl github check` to see what GitHub reports.")
                .action(CheckAction::Command {
                    command: "piquelctl github check".to_owned(),
                }),
        }
    }

    /// Reports the webhook hostname GitHub delivers pushes to, and what
    /// serves it; unconfigured without one.
    fn webhook_check(&self) -> SystemCheck {
        let addresses = self.addresses();
        match (addresses.webhook_url(), addresses.webhook_readiness()) {
            (Some(url), Some(readiness)) => SystemCheck::new(
                SystemCheckId::WebhookHostname,
                CheckState::Ready,
                format!("The webhook URL to give GitHub is {url}. {readiness}"),
            ),
            _ => SystemCheck::new(
                SystemCheckId::WebhookHostname,
                CheckState::Unconfigured,
                "no webhook hostname is set, so GitHub can't deliver pushes: applications that deploy on push by polling still find them, those waiting for the webhook don't",
            )
            .next_step("Set one with `piquelctl addresses set-webhook`, or on the Addresses card in Settings.")
            .action(CheckAction::configure(PublicHostname::Webhooks.setting())),
        }
    }

    /// Reports the build machine's latest check: pending before the first,
    /// ready when it answered, and when it didn't, blocked if
    /// `build.unavailable` fails deployments or degraded if they build on
    /// this host instead.
    fn builder_check(&self) -> SystemCheck {
        let check =
            |state, message: String| SystemCheck::new(SystemCheckId::Builder, state, message);
        let Some(builder) = &self.builder else {
            return check(
                CheckState::Unconfigured,
                "no build machine is set up, so images build on this host's Docker Engine"
                    .to_owned(),
            );
        };
        let status = builder.status();
        let again = CheckAction::Command {
            command: "piquelctl builder check".to_owned(),
        };
        match status.last_check {
            None => check(
                CheckState::Pending,
                format!(
                    "{} has not been checked yet; the next build checks it",
                    status.endpoint
                ),
            )
            .next_step("Run `piquelctl builder check`.")
            .action(again),
            Some(last) if last.reachable => check(
                CheckState::Ready,
                format!(
                    "{} and its build registry answered, as of {}",
                    status.endpoint,
                    piqueld_core::observability::UtcTime(last.checked_at_ms).rfc3339()
                ),
            ),
            Some(last) => {
                let (state, effect) = match self.store.settings().build.unavailable {
                    WhenUnavailable::Fail => (CheckState::Blocked, "deployments that build fail"),
                    WhenUnavailable::Local => (
                        CheckState::Degraded,
                        "deployments build on this host instead",
                    ),
                };
                check(
                    state,
                    format!(
                        "{}: {}, so {effect}",
                        status.endpoint,
                        last.message.as_deref().unwrap_or("did not answer")
                    ),
                )
                .next_step(
                    "Start the build machine or its registry, then run `piquelctl builder check`.",
                )
                .action(again)
            }
        }
    }

    /// Reports export to the installation's `[telemetry]` collector:
    /// unconfigured without an endpoint, pending until connected, degraded
    /// while exports fail.
    fn telemetry_check(&self) -> SystemCheck {
        let check =
            |state, message: String| SystemCheck::new(SystemCheckId::Telemetry, state, message);
        let Some(destination) = self
            .telemetry
            .destinations()
            .into_iter()
            .find(|destination| destination.receiver.is_none())
        else {
            return check(
                CheckState::Unconfigured,
                "no [telemetry] endpoint is set".to_owned(),
            );
        };
        let state = match (destination.failing, destination.connected) {
            (true, _) => CheckState::Degraded,
            (false, true) => CheckState::Ready,
            (false, false) => CheckState::Pending,
        };
        let dropped = match destination.dropped {
            0 => String::new(),
            dropped => format!(", with {dropped} records dropped since the daemon started"),
        };
        let check = check(
            state,
            format!(
                "{} is {}{dropped}",
                destination.endpoint,
                destination.state()
            ),
        );
        if state == CheckState::Degraded {
            check.next_step("Check the collector and the network to it; daemon logs have details.")
        } else {
            check
        }
    }

    /// Reports the push relay registration: unconfigured while
    /// `push.enabled` keeps its default, disabled once turned off, pending
    /// while registering or removing, degraded while the relay fails.
    fn push_check(&self) -> SystemCheck {
        use crate::push::PushState;
        let check =
            |state, message: String| SystemCheck::new(SystemCheckId::PushRelay, state, message);
        let relay = self.push.relay_url();
        match (self.store.settings().push.enabled, self.push.state()) {
            (_, PushState::Failing(error)) => check(CheckState::Degraded, error)
                .next_step("Check the network to the relay; piqueld retries every five minutes, and daemon logs have details."),
            (false, PushState::Pending | PushState::Registered { .. }) => check(
                CheckState::Pending,
                "push.enabled is off; removing the registration from its relay".to_owned(),
            ),
            (false, PushState::Off) => {
                let default = self.store.setting_views().into_iter().any(|setting| {
                    setting.key == piqueld_core::settings::PushSettings::ENABLED
                        && setting.source == SettingSource::Default
                });
                if default {
                    check(
                        CheckState::Unconfigured,
                        format!("push.enabled is off, as it is by default, so piqueld sends {relay} nothing"),
                    )
                } else {
                    check(
                        CheckState::Disabled,
                        format!("push.enabled is turned off, so piqueld sends {relay} nothing"),
                    )
                }
            }
            (true, PushState::Registered { enrolled_at_ms }) => check(
                CheckState::Ready,
                format!(
                    "registered with {relay} since {}",
                    piqueld_core::observability::UtcTime(enrolled_at_ms).rfc3339()
                ),
            ),
            (true, PushState::Off | PushState::Pending) => {
                check(CheckState::Pending, format!("registering with {relay}"))
            }
        }
    }

    /// Runs an ingress `check`, failing check `id` if it takes longer than
    /// [`CHECK_TIMEOUT`]. Skipped without ingress, as in tests.
    async fn ingress_check(
        id: SystemCheckId,
        check: Option<impl Future<Output = SystemCheck>>,
    ) -> SystemCheck {
        let Some(check) = check else {
            return SystemCheck::new(
                id,
                CheckState::Disabled,
                "ingress is not managed by this daemon",
            );
        };
        tokio::time::timeout(CHECK_TIMEOUT, check)
            .await
            .unwrap_or_else(|_| {
                SystemCheck::new(
                    id,
                    CheckState::Blocked,
                    "Docker Engine did not answer in time",
                )
                .next_step("Check that Docker Engine is running and responsive.")
            })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Ingress left at its default is unconfigured until the gateway's first
    /// pass, then degraded when that pass can't stop the gateway.
    #[tokio::test]
    async fn default_ingress_is_unconfigured_until_a_pass_fails_to_stop_it() {
        let directory = tempfile::tempdir().expect("the temp dir is created");
        let (service, ingress) = super::super::dns::tests::service(directory.path(), false).await;
        let check = service.gateway_check().await;
        assert_eq!(check.state, Some(CheckState::Unconfigured), "{check:?}");
        drop(ingress.refresh().await);
        let check = service.gateway_check().await;
        assert_eq!(check.state, Some(CheckState::Degraded), "{check:?}");
    }

    #[tokio::test]
    async fn only_piqueld_liveness_responses_pass() {
        for (body, expected) in [
            (r#"{"status":"ok"}"#.to_owned(), true),
            ("<!doctype html><title>Welcome</title>".into(), false),
            (
                format!(r#"{{"status":"ok","padding":"{}"}}"#, "x".repeat(2048)),
                false,
            ),
        ] {
            let response = reqwest::Response::from(http::Response::new(body));
            assert_eq!(CheckSettings::is_liveness(response).await, expected);
        }
        let truncated = futures_util::stream::iter([
            Ok(br#"{"status":"ok"}"#.to_vec()),
            Err(std::io::Error::from(std::io::ErrorKind::ConnectionReset)),
        ]);
        let response =
            reqwest::Response::from(http::Response::new(reqwest::Body::wrap_stream(truncated)));
        assert!(!CheckSettings::is_liveness(response).await);
    }

    /// A certificate rustls rejects fails the check; another TLS failure,
    /// such as a peer that hangs up mid-handshake, only warns, even when the
    /// URL in the error's text says "certificate".
    #[tokio::test]
    async fn only_an_untrusted_certificate_fails_the_public_url_check() {
        use openssl::{
            asn1::Asn1Time,
            ssl::{SslAcceptor, SslMethod},
        };
        let signed = crate::certificate::SelfSigned::new(
            &Asn1Time::days_from_now(0).expect("days from now succeeds"),
            &Asn1Time::days_from_now(1).expect("days from now succeeds"),
        );
        let mut acceptor = SslAcceptor::mozilla_intermediate_v5(SslMethod::tls())
            .expect("the acceptor is created");
        acceptor
            .set_private_key(&signed.key)
            .expect("set private key succeeds");
        acceptor
            .set_certificate(&signed.certificate)
            .expect("set certificate succeeds");
        let acceptor = acceptor.build();
        for (self_signed, state, message) in [
            (
                true,
                CheckState::Blocked,
                "serves a certificate this host does not trust",
            ),
            (
                false,
                CheckState::Degraded,
                "is not reachable from this host",
            ),
        ] {
            let listener = std::net::TcpListener::bind("127.0.0.1:0").expect("the listener binds");
            let port = listener
                .local_addr()
                .expect("the listener has an address")
                .port();
            let acceptor = acceptor.clone();
            let server = std::thread::spawn(move || {
                let (stream, _) = listener.accept().expect("the client connects");
                if self_signed {
                    acceptor
                        .accept(stream)
                        .expect_err("the client rejects the certificate");
                }
            });
            let settings = CheckSettings {
                public_url: format!("https://localhost:{port}"),
                runtime_dir: PathBuf::from("/run/piqueld"),
                backups: Backups::new("/var/lib/piqueld"),
            };
            let check = settings.public_url_check().await;
            server.join().expect("the server finishes");
            assert_eq!(check.state, Some(state), "{}", check.message);
            assert!(check.message.contains(message), "{}", check.message);
        }
        let listener = std::net::TcpListener::bind("127.0.0.1:0").expect("the listener binds");
        let address = listener.local_addr().expect("the listener has an address");
        let server = std::thread::spawn(move || drop(listener.accept()));
        let error = reqwest::Client::builder()
            .no_proxy()
            .resolve("certificate.example", address)
            .build()
            .expect("the client builds")
            .get(format!(
                "https://certificate.example:{}/health",
                address.port()
            ))
            .send()
            .await
            .expect_err("the peer hangs up mid-handshake");
        server.join().expect("the server finishes");
        assert!(CheckSettings::causes(&error).contains("certificate"));
        assert!(!CheckSettings::untrusted_certificate(&error));
    }

    #[tokio::test]
    async fn the_public_url_is_checked_as_a_normalized_origin() {
        let settings = CheckSettings {
            public_url: "HTTP://LOCALHOST:7845/".into(),
            runtime_dir: PathBuf::from("/run/piqueld"),
            backups: Backups::new("/var/lib/piqueld"),
        };
        let check = settings.public_url_check().await;
        assert_eq!(check.state, Some(CheckState::Degraded));
        assert!(
            check
                .message
                .starts_with("http://localhost:7845 is a local development origin"),
            "{}",
            check.message
        );
    }
}

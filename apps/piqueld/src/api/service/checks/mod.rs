//! Installation checks for `GET /api/v1/system/checks`: each inspects the
//! live installation read-only and suggests a next step when it is not as
//! expected. Checks owned by other parts of the daemon live with them, such
//! as [`crate::ingress::Ingress::docker_check`].

mod mcp;

use super::{
    ApplicationError, ApplicationService, addresses::PublicHostname, github::GithubAnswer,
};
use crate::{backup::Backups, ingress::Ingress};
use piqueld_core::ErrorChain as _;
use piqueld_core::api::{
    CheckAction, CheckState, PublicIngressStatus, PublicTraffic, SettingSource, SystemCheck,
    SystemCheckId, SystemChecks, TailnetStatus, TailscaleCapability,
};
use piqueld_core::build_machine::{BuildMachinePart, WhenUnavailable};
use piqueld_core::github::{GithubDelivery, GithubStatus};
use piqueld_core::settings::{INGRESS_PRIVATE, INGRESS_PUBLIC};
use piqueld_core::tailnet::BackendState;
use std::{os::unix::fs::MetadataExt, path::PathBuf, time::Duration};

/// Longest a check that talks to the network or Docker may take.
pub(super) const CHECK_TIMEOUT: Duration = Duration::from_secs(5);

/// A completed probe of one MCP hostname.
pub(super) struct McpObservation {
    /// Public hostname the daemon checked.
    host: String,
    /// When discovery finished.
    at: tokio::time::Instant,
    /// Verdict shared with callers checking the same hostname.
    check: SystemCheck,
}

/// The next step of a check that a failing gateway degrades.
const GATEWAY_DETAILS: &str =
    "The ingress status on the Daemon status page and the daemon logs have details.";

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

/// The next step that lets people sign in at the tailnet node's address.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum MoveToTailnet {
    /// Setup does it all, before the first account exists.
    Setup,
    /// Another move of the dashboard is pending: finish it or roll it back.
    Pending,
    /// The node serves: move the dashboard to it.
    Move,
    /// The node is connected but doesn't serve yet.
    Finish,
    /// Connect a node.
    Connect,
}

impl MoveToTailnet {
    /// The command that takes the step.
    const fn command(self) -> &'static str {
        match self {
            Self::Setup => "piquelctl setup --tailscale",
            Self::Pending => "piquelctl addresses status",
            Self::Move => "piquelctl addresses move-dashboard --tailscale",
            Self::Finish => "piquelctl tailnet status",
            Self::Connect => "piquelctl tailnet connect",
        }
    }

    /// What to do, as a clause naming the command, without a final full
    /// stop.
    fn advice(self) -> String {
        let command = self.command();
        match self {
            Self::Setup | Self::Move => format!(
                "move the dashboard to your tailnet with `{command}`, or to a hostname of your own with `--domain` instead"
            ),
            Self::Pending => {
                format!(
                    "first finish the pending dashboard move or roll it back, as `{command}` says"
                )
            }
            Self::Finish => format!(
                "finish connecting the tailnet node, as `{command}` says, then run `{}`",
                Self::Move.command()
            ),
            Self::Connect => format!(
                "connect a tailnet node with `{command}`, then run `{}`",
                Self::Move.command()
            ),
        }
    }
}

/// Why piqueld didn't answer its liveness probe at an origin.
#[derive(Debug, thiserror::Error)]
pub(super) enum LivenessError {
    /// The HTTP client couldn't be created.
    #[error("could not create an HTTPS client")]
    Client(#[source] reqwest::Error),
    /// The origin serves a certificate this host doesn't trust.
    #[error("{0} serves a certificate this host does not trust")]
    Certificate(String, #[source] reqwest::Error),
    /// The request to the origin failed.
    #[error("{0} is not reachable from this host")]
    Unreachable(String, #[source] reqwest::Error),
    /// Something else answered at the URL, with this status.
    #[error("{0} answered {1} without piqueld's liveness response")]
    NotPiqueld(url::Url, reqwest::StatusCode),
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
    /// `to_tailnet` is the next step toward signing in at the tailnet node's
    /// address, as [`ApplicationService::move_to_tailnet`] gives it.
    async fn public_url_check(&self, to_tailnet: Option<MoveToTailnet>) -> SystemCheck {
        let check =
            |status, message: String| SystemCheck::new(SystemCheckId::PublicUrl, status, message);
        let url = match piqueld_config::AuthConfig::validate_origin(&self.public_url) {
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
        let origin = url.origin().ascii_serialization();
        if url.scheme() != "https" {
            let local = check(
                CheckState::Degraded,
                format!(
                    "{origin} is a local development origin: passkeys work only in a browser on this host"
                ),
            );
            return match to_tailnet {
                Some(step) => local
                    .next_step(format!("To sign in from other devices, {}.", step.advice()))
                    .action(CheckAction::command(step.command())),
                None => local
                    .next_step("Set auth.public_url to an HTTPS origin.")
                    .action(Self::public_url_action()),
            };
        }
        let Err(error) = Self::request_liveness(url).await else {
            return check(
                CheckState::Ready,
                format!(
                    "{origin} answers from this host with a trusted certificate; browsers elsewhere also need DNS and network access to it"
                ),
            );
        };
        let message = error.chain();
        match &error {
            LivenessError::Client(cause) => check(CheckState::Blocked, format!("{error}: {cause}")),
            LivenessError::NotPiqueld(..) => check(CheckState::Degraded, message)
                .next_step("Point auth.public_url's host at this daemon, or forward its requests to piqueld."),
            LivenessError::Certificate(..) => check(CheckState::Blocked, message)
                .next_step("Serve a certificate from a publicly trusted CA for this hostname; browsers reject it too."),
            LivenessError::Unreachable(..) => check(CheckState::Degraded, message)
                .next_step("Check its DNS records and firewall. Browsers may still reach it when this host cannot, such as without NAT hairpinning."),
        }
    }

    /// Returns a client builder with a request timeout, no redirects and no proxy.
    fn probe_client() -> reqwest::ClientBuilder {
        reqwest::Client::builder()
            .timeout(CHECK_TIMEOUT)
            .redirect(reqwest::redirect::Policy::none())
            .no_proxy()
    }

    /// Requests piqueld's liveness probe at the origin `url`, within
    /// [`CHECK_TIMEOUT`] and without redirects or a proxy. An HTTPS origin
    /// needs a certificate this host trusts.
    ///
    /// # Errors
    /// Why piqueld didn't answer there.
    pub(super) async fn request_liveness(mut url: url::Url) -> Result<(), LivenessError> {
        let origin = url.origin().ascii_serialization();
        url.set_path("/health");
        let client = Self::probe_client()
            .build()
            .map_err(LivenessError::Client)?;
        let response = client.get(url.clone()).send().await.map_err(|error| {
            if Self::untrusted_certificate(&error) {
                LivenessError::Certificate(origin, error)
            } else {
                LivenessError::Unreachable(origin, error)
            }
        })?;
        let status = response.status();
        if status.is_success() && Self::is_liveness(response).await {
            Ok(())
        } else {
            Err(LivenessError::NotPiqueld(url, status))
        }
    }

    /// What the public URL check's next steps change: `auth.public_url`.
    fn public_url_action() -> CheckAction {
        CheckAction::configure("auth.public_url")
    }

    /// Whether `response` carries piqueld's liveness body, `{"status":"ok"}`,
    /// with a `setup_id` or without.
    /// At most 1 KiB is read, so another site's page cannot stall the check.
    async fn is_liveness(response: reqwest::Response) -> bool {
        Self::read_document(response, 1024)
            .await
            .is_some_and(|mut body| {
                body.remove("setup_id");
                serde_json::Value::Object(body) == serde_json::json!({"status": "ok"})
            })
    }

    /// Reads a JSON object of at most `limit` bytes, or returns `None` if
    /// the body is too large, incomplete or invalid.
    async fn read_document(
        mut response: reqwest::Response,
        limit: usize,
    ) -> Option<serde_json::Map<String, serde_json::Value>> {
        let mut body = Vec::new();
        loop {
            match response.chunk().await {
                Ok(Some(chunk)) if body.len() + chunk.len() <= limit => {
                    body.extend_from_slice(&chunk);
                }
                Ok(None) => break,
                Ok(Some(_)) | Err(_) => return None,
            }
        }
        serde_json::from_slice(&body).ok()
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
        let to_tailnet = self.move_to_tailnet().await;
        let (
            public_url,
            docker,
            ports,
            gateway,
            dns,
            certificates,
            [github, webhook],
            mcp,
            secret_key,
            runtime,
        ) = tokio::join!(
            settings.public_url_check(to_tailnet),
            Self::ingress_check(SystemCheckId::Docker, ingress.map(Ingress::docker_check)),
            Self::ingress_check(
                SystemCheckId::IngressPorts,
                ingress.map(Ingress::ports_check)
            ),
            self.gateway_check(),
            self.dns_check(),
            self.certificates_check(),
            self.github_checks(),
            self.mcp_check(),
            self.store.secret_key_check(),
            settings.runtime_check(),
        );
        Ok(SystemChecks {
            checks: vec![
                public_url,
                self.tailnet_check(to_tailnet),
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
                webhook,
                mcp,
                self.builder_check(),
                self.telemetry_check().await,
            ],
        })
    }

    /// Reports the tailnet node's login and certificate from its latest
    /// status. A node still starting is pending, and one the configuration
    /// file turns off disabled. A node that serves is ready wherever people
    /// sign in: when that is another address, the message names it, and the
    /// command of `to_tailnet`, if any.
    pub(super) fn tailnet_check(&self, to_tailnet: Option<MoveToTailnet>) -> SystemCheck {
        let status = self.tailnet_status();
        let check = |state, message: &str| SystemCheck::new(SystemCheckId::Tailnet, state, message);
        let TailnetStatus {
            enabled,
            healthy,
            public_url_matches,
            ..
        } = status;
        match (enabled, healthy, public_url_matches) {
            _ if self.tailnet_off() => check(CheckState::Disabled, &status.message),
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
            (true, true, false) => check(
                CheckState::Ready,
                &format!(
                    "the node serves {}, and people sign in at {}{}",
                    status.url.as_deref().unwrap_or("its HTTPS origin"),
                    self.public_url,
                    to_tailnet.map_or_else(
                        || ", which the configuration file sets".to_owned(),
                        |step| {
                            let advice = match step {
                                MoveToTailnet::Setup | MoveToTailnet::Move => {
                                    format!("run `{}`", step.command())
                                }
                                _ => step.advice(),
                            };
                            format!(". To sign in at the node's address instead, {advice}")
                        }
                    )
                ),
            ),
            (true, true, true) => check(
                CheckState::Ready,
                &format!(
                    "{} is logged in and serves the dashboard's address",
                    status.dns_name.as_deref().unwrap_or("the node")
                ),
            ),
        }
    }

    /// Reports whether the managed gateway serves routes: unconfigured
    /// while `ingress.public` and `ingress.private` are unset, disabled once
    /// either is set off and neither on, each only while the gateway stopped
    /// or has not run yet, pending while the gateway or the apps node starts,
    /// or a listener or tunnel switch applies, degraded while the gateway,
    /// its tunnel or the private listener fails, or a person must log the
    /// apps node in or approve it.
    async fn gateway_check(&self) -> SystemCheck {
        let check = |state, message: &str| SystemCheck::new(SystemCheckId::Ingress, state, message);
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
                return check(CheckState::Degraded, &ingress.message).next_step(GATEWAY_DETAILS);
            }
        }
        if !ingress.enabled {
            let unset = self.store.setting_views().into_iter().all(|setting| {
                ![INGRESS_PUBLIC, INGRESS_PRIVATE].contains(&setting.key.as_str())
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
            return if self
                .ingress
                .as_ref()
                .is_some_and(|gateway| !gateway.reconciled())
            {
                check(CheckState::Pending, &ingress.message)
            } else {
                check(CheckState::Degraded, &ingress.message).next_step(GATEWAY_DETAILS)
            };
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
            return check(CheckState::Degraded, message).next_step(GATEWAY_DETAILS);
        }
        let private = &ingress.private;
        if !private.healthy {
            let message = |cause: &str| format!("private routes: {cause}");
            return match self.apps_node(private).await {
                Ok(node) if node.state == CheckState::Pending => {
                    check(CheckState::Pending, &message(&node.message))
                }
                Ok(TailscaleCapability {
                    message: cause,
                    next_step: Some(next),
                    ..
                }) => check(CheckState::Degraded, &message(&cause)).next_step(next),
                Ok(_) => check(CheckState::Degraded, &message(&private.message))
                    .next_step(GATEWAY_DETAILS),
                Err(error) => check(CheckState::Degraded, &error.chain()),
            };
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
        if providers.len() <= self.file_dns_providers().len() {
            let saved = match self.active_dns_accounts().await {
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
        let refresh = CheckAction::command("piquelctl dns refresh");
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

    /// The next step toward signing in at the tailnet node's address; `None`
    /// while the configuration file sets the dashboard's address or, unless
    /// a move is pending, turns the node off.
    pub(super) async fn move_to_tailnet(&self) -> Option<MoveToTailnet> {
        let node = self.tailnet_status();
        if self.addresses().public_url_pinned() {
            None
        } else if matches!(self.store.dashboard_move().await, Ok(Some(_))) {
            Some(MoveToTailnet::Pending)
        } else if self.tailnet_off() {
            None
        } else if matches!(self.auth_initialized().await, Ok(false)) {
            Some(MoveToTailnet::Setup)
        } else if node.healthy {
            Some(MoveToTailnet::Move)
        } else if node.enabled {
            Some(MoveToTailnet::Finish)
        } else {
            Some(MoveToTailnet::Connect)
        }
    }

    /// Reports the GitHub App and the webhook hostname, from piqueld's own
    /// state and one answer from GitHub (see [`Self::github_answer`]).
    async fn github_checks(&self) -> [SystemCheck; 2] {
        let asked = async {
            let answer = self.github_answer(&self.github().await?).await;
            let status = self.github().await?;
            let answer = answer.filter(|_| status.app.is_some());
            Ok::<_, ApplicationError>((status, answer))
        };
        let (status, answer) = match asked.await {
            Ok(asked) => asked,
            Err(error) => {
                return [SystemCheckId::GithubApp, SystemCheckId::WebhookHostname]
                    .map(|id| SystemCheck::new(id, CheckState::Degraded, error.chain()));
            }
        };
        [
            Self::github_check(&status, answer.as_ref()),
            self.webhook_check(&status, answer.as_ref()).await,
        ]
    }

    /// The GitHub App's [`GithubStatus::readiness`] with GitHub's `answer`:
    /// degraded when GitHub refuses the app or piqueld can't read its
    /// credentials, and pending instead of ready while GitHub can't be asked.
    fn github_check(status: &GithubStatus, answer: Option<&GithubAnswer>) -> SystemCheck {
        let again = CheckAction::command("piquelctl github check");
        match answer {
            None => status.readiness(None),
            Some(GithubAnswer::Checked(check)) => status.readiness(Some(check)),
            Some(GithubAnswer::Refused(reason)) => SystemCheck::new(
                SystemCheckId::GithubApp,
                CheckState::Degraded,
                format!("piqueld can't use the GitHub App: {reason}"),
            )
            .next_step(if status.source == SettingSource::Configured {
                "Check that GitHub still has the app, and that `[github.app]` in the configuration file matches it, then restart piqueld."
            } else {
                "Check the app on GitHub. If it is gone or its key was revoked, disconnect it and connect another with `piquelctl github connect`."
            })
            .action(again),
            Some(GithubAnswer::Unreadable(reason)) => SystemCheck::new(
                SystemCheckId::GithubApp,
                CheckState::Degraded,
                format!("piqueld can't read the GitHub App's credentials: {reason}"),
            )
            .next_step("Follow the next step of the Secret key check, then check again.")
            .action(again),
            Some(GithubAnswer::Unverified(reason)) => {
                let check = status.readiness(None);
                if check.state == Some(CheckState::Degraded) {
                    return check;
                }
                SystemCheck::new(
                    SystemCheckId::GithubApp,
                    CheckState::Pending,
                    format!("{} GitHub hasn't confirmed the app: {reason}", check.message),
                )
                .next_step("Check that this host reaches api.github.com, then check again.")
                .action(again)
            }
        }
    }

    /// Reports whether GitHub's deliveries reach piqueld on the webhook
    /// hostname: unconfigured without one, degraded while the gateway that
    /// should serve it fails or GitHub's latest delivery in `answer` got
    /// lost, ready once piqueld accepted a delivery, and pending until then,
    /// with the next step of [`Self::github_check`] while that is degraded.
    async fn webhook_check(
        &self,
        status: &GithubStatus,
        answer: Option<&GithubAnswer>,
    ) -> SystemCheck {
        let verdict = |state, message: String| {
            SystemCheck::new(SystemCheckId::WebhookHostname, state, message)
        };
        let addresses = self.addresses();
        let (Some(url), Some(served)) = (addresses.webhook_url(), addresses.webhook_readiness())
        else {
            return verdict(
                CheckState::Unconfigured,
                "no webhook hostname is set, so GitHub can't deliver pushes: applications that deploy on push by polling still find them, those waiting for the webhook don't".to_owned(),
            )
            .next_step("Set one with `piquelctl addresses set-webhook`, or on the Addresses card in Settings.")
            .action(CheckAction::configure(PublicHostname::Webhooks.setting()));
        };
        if let Some(gateway) = &self.ingress
            && addresses.public_traffic != PublicTraffic::Off
        {
            let ingress = gateway.status().await;
            let failure = match &ingress.public {
                _ if !ingress.gateway => Some((gateway.reconciled(), ingress.message.as_str())),
                _ if !gateway.is_converged() => Some((
                    false,
                    "the gateway is applying a change to how routes arrive",
                )),
                PublicIngressStatus::Tunnel {
                    connected: false,
                    message,
                    ..
                } => Some((true, message.as_str())),
                _ => None,
            };
            if let Some((failed, reason)) = failure {
                return if failed {
                    verdict(
                        CheckState::Degraded,
                        format!("piqueld doesn't serve {url}: {reason}"),
                    )
                    .next_step(GATEWAY_DETAILS)
                } else {
                    verdict(
                        CheckState::Pending,
                        format!("piqueld doesn't serve {url} yet: {reason}"),
                    )
                };
            }
        }
        let checked = match answer {
            Some(GithubAnswer::Checked(check)) => Some(check),
            _ => None,
        };
        let elsewhere = checked.is_some_and(|check| !check.webhook_matches(status));
        let delivery = checked.and_then(|check| check.delivery_to(status));
        let arrived =
            status.last_delivery_ms.is_some() || delivery.is_some_and(GithubDelivery::accepted);
        if let Some(delivery) =
            delivery.filter(|delivery| !delivery.succeeded() && (delivery.lost() || !arrived))
        {
            return verdict(
                if delivery.lost() {
                    CheckState::Degraded
                } else {
                    CheckState::Pending
                },
                format!("{} to {url}. {served}", delivery.failure()),
            )
            .next_step(format!(
                "{}.",
                delivery.hint(status.source).unwrap_or_default()
            ));
        }
        if arrived {
            return verdict(
                CheckState::Ready,
                format!("piqueld accepted a delivery from GitHub at {url}"),
            );
        }
        let app = Self::github_check(status, answer);
        let (missing, next) = match &status.app {
            None => (
                "no GitHub App is connected to deliver there",
                "Connect one with `piquelctl github connect --mode push`, or on the GitHub card in Settings.",
            ),
            Some(app) if !app.webhook && status.source == SettingSource::Configured => (
                "the GitHub App gives repository access only",
                "To receive pushes, set the webhook URL and a secret in the app's settings on GitHub and the same secret in `github.app.webhook_secret_file`, then restart piqueld.",
            ),
            Some(app) if !app.webhook => (
                "the GitHub App gives repository access only",
                "To receive pushes, turn push delivery on with `piquelctl github webhook enable`, or on the GitHub card in Settings.",
            ),
            Some(_) => (
                if elsewhere {
                    "GitHub doesn't deliver the app's pushes there"
                } else {
                    "none arrived since piqueld started or the webhook changed"
                },
                "Push to a repository the app is installed on, then check again.",
            ),
        };
        verdict(
            CheckState::Pending,
            format!("no delivery confirmed {url}: {missing}. {served}"),
        )
        .next_step(match app.next_step {
            Some(repair) if app.state == Some(CheckState::Degraded) => repair,
            _ => next.to_owned(),
        })
    }

    /// Reports the build machine's latest check: pending before the first,
    /// ready when it answered, and when it didn't, blocked if
    /// `build.unavailable` fails deployments or degraded if they build on
    /// this host instead, with the next step for the part that didn't
    /// answer or a failed Buildx registration.
    fn builder_check(&self) -> SystemCheck {
        let check =
            |state, message: String| SystemCheck::new(SystemCheckId::Builder, state, message);
        let unavailable = |reason: String| {
            let (state, effect) = match self.store.settings().build.unavailable {
                WhenUnavailable::Fail => (CheckState::Blocked, "deployments that build fail"),
                WhenUnavailable::Local => (
                    CheckState::Degraded,
                    "deployments build on this host instead",
                ),
            };
            check(state, format!("{reason}, so {effect}"))
        };
        let builder = match self.build_machine.current() {
            Ok(Some(builder)) => builder,
            Ok(None) => {
                return check(
                    CheckState::Unconfigured,
                    "no build machine is set up, so images build on this host's Docker Engine"
                        .to_owned(),
                );
            }
            Err(error) => {
                return unavailable(error.to_string()).next_step(
                    "Check the daemon log, then reconnect with `piquelctl builder connect`.",
                );
            }
        };
        let status = builder.status();
        let again = CheckAction::command("piquelctl builder check");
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
                unavailable(format!(
                    "{}: {}",
                    status.endpoint,
                    last.message.as_deref().unwrap_or("did not answer")
                ))
                .next_step(match last.failed {
                    Some(BuildMachinePart::Buildkit) => {
                        "Check that BuildKit is running and this host trusts its certificate, then run `piquelctl builder check`."
                    }
                    Some(BuildMachinePart::Registry) => {
                        "Check that this host can reach the registry’s /v2/ API without signing in, then run `piquelctl builder check`."
                    }
                    None => {
                        "Start the build machine or its registry, then run `piquelctl builder check`."
                    }
                })
                .action(again)
            }
        }
    }

    /// Reports the installation collector as degraded if it failed to load
    /// or exports keep failing, and pending until it connects.
    pub(super) async fn telemetry_check(&self) -> SystemCheck {
        let check =
            |state, message: String| SystemCheck::new(SystemCheckId::Telemetry, state, message);
        let Some(destination) = self.telemetry.collector() else {
            if !matches!(self.store.telemetry_export().await, Ok(None)) {
                return check(
                    CheckState::Degraded,
                    "the saved telemetry collector could not be loaded".to_owned(),
                )
                .next_step("Check the daemon logs. If the secret key is missing or wrong, restore it and restart piqueld. If the collector accepts exports without headers, you can remove the saved headers in Settings.");
            }
            return check(
                CheckState::Unconfigured,
                "no telemetry collector is set".to_owned(),
            )
            .next_step("Set a collector in Settings, or run `piquelctl telemetry set`.");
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
    use piqueld_core::github::GithubCheck;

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

    /// A gateway that never came up fails the webhook hostname it serves.
    #[tokio::test]
    async fn a_failed_gateway_degrades_the_webhook_hostname() {
        let directory = tempfile::tempdir().expect("the temp dir is created");
        let (service, ingress) = super::super::dns::tests::service(directory.path(), true).await;
        let service = service.with_webhook_hostname(Some(
            piqueld_core::manifest::Hostname::parse("hooks.example.com")
                .expect("the hostname parses"),
        ));
        for state in [CheckState::Pending, CheckState::Degraded] {
            let [_, webhook] = service.github_checks().await;
            assert_eq!(webhook.state, Some(state), "{webhook:?}");
            drop(ingress.refresh().await);
        }
    }

    #[tokio::test]
    async fn only_piqueld_liveness_responses_pass() {
        for (body, expected) in [
            (r#"{"status":"ok"}"#.to_owned(), true),
            (r#"{"status":"ok","setup_id":"id"}"#.into(), true),
            (r#"{"status":"ok","service":"billing"}"#.into(), false),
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
            let check = settings.public_url_check(None).await;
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
        assert!(error.chain().contains("certificate"));
        assert!(!CheckSettings::untrusted_certificate(&error));
    }

    #[tokio::test]
    async fn the_public_url_is_checked_as_a_normalized_origin() {
        let settings = CheckSettings {
            public_url: "HTTP://LOCALHOST:7845/".into(),
            runtime_dir: PathBuf::from("/run/piqueld"),
            backups: Backups::new("/var/lib/piqueld"),
        };
        let check = settings.public_url_check(None).await;
        assert_eq!(check.state, Some(CheckState::Degraded));
        assert!(
            check
                .message
                .starts_with("http://localhost:7845 is a local development origin"),
            "{}",
            check.message
        );
    }

    /// A node that serves is ready though people sign in elsewhere, and its
    /// message names the move command unless the file sets the address. A
    /// node the file turns off has no command to connect it.
    #[tokio::test]
    async fn a_serving_node_is_ready_wherever_people_sign_in() {
        let directory = tempfile::tempdir().expect("the temp dir is created");
        let (service, _) = super::super::dns::tests::service(directory.path(), false).await;
        let (_status, receiver) = tokio::sync::watch::channel(TailnetStatus {
            enabled: true,
            healthy: true,
            state: BackendState::Running,
            url: Some("https://piqueld.tail.ts.net".into()),
            ..TailnetStatus::default()
        });
        let service = service
            .with_public_url("http://localhost:7845")
            .with_tailnet(crate::tailnet::TailnetControl::pinned(receiver));
        let step = service.move_to_tailnet().await;
        assert_eq!(step, Some(MoveToTailnet::Setup));
        for (step, message) in [
            (step, "run `piquelctl setup --tailscale`"),
            (None, "which the configuration file sets"),
        ] {
            let check = service.tailnet_check(step);
            assert_eq!(check.state, Some(CheckState::Ready), "{check:?}");
            assert!(check.message.contains(message), "{}", check.message);
        }
        let off = service.with_tailnet(crate::tailnet::TailnetControl::off());
        assert_eq!(off.move_to_tailnet().await, None);
    }

    /// Connects a GitHub App whose key GitHub would refuse, receiving pushes
    /// when `push`.
    async fn connect_app(service: &ApplicationService, push: bool) {
        let app = piqueld_store::NewGithubApp {
            id: 7,
            slug: "piqueld-test".into(),
            name: "piqueld-test".into(),
            owner: piqueld_core::github::GithubLogin::parse("example").expect("the login parses"),
            organization: false,
            private_key: "not a key, so asking GitHub fails before a request"
                .to_owned()
                .into(),
            webhook_secret: push.then(|| "secret".to_owned().into()),
        };
        (service
            .store
            .connect_github_app(piqueld_store::Actor::Daemon, app))
        .await
        .expect("the app connects");
    }

    /// With public traffic off, only a delivery proves that a reverse proxy
    /// forwards the webhook hostname; one GitHub lost on the way is a
    /// failure, and one piqueld refused still reached it. None counts
    /// while GitHub delivers to another URL, or once push delivery is off.
    #[tokio::test]
    async fn a_webhook_hostname_is_ready_only_once_a_delivery_arrives() {
        let directory = tempfile::tempdir().expect("the temp dir is created");
        let (service, _) = super::super::dns::tests::service(directory.path(), false).await;
        let service = service.with_webhook_hostname(Some(
            piqueld_core::manifest::Hostname::parse("hooks.example.com")
                .expect("the hostname parses"),
        ));
        connect_app(&service, true).await;
        let status = service.github().await.expect("the status loads");
        let answered = |status_code| {
            GithubAnswer::Checked(GithubCheck {
                webhook_url: status.webhook_url.clone(),
                latest_delivery: Some(GithubDelivery {
                    delivered_at: "2026-12-15T10:00:00Z".into(),
                    event: "push".into(),
                    status_code,
                    status: "OK".into(),
                }),
                ..GithubCheck::default()
            })
        };
        for (answer, state) in [
            (None, CheckState::Pending),
            (Some(answered(204)), CheckState::Ready),
            (Some(answered(200)), CheckState::Pending),
            (Some(answered(401)), CheckState::Pending),
            (Some(answered(0)), CheckState::Degraded),
        ] {
            let found = service.webhook_check(&status, answer.as_ref()).await;
            assert_eq!(found.state, Some(state), "{found:?}");
        }
        service.note_github_delivery(piqueld_store::now_ms(), None);
        let [_, webhook] = service.github_checks().await;
        assert_eq!(webhook.state, Some(CheckState::Ready), "{webhook:?}");
        (service.github_elsewhere).store(true, std::sync::atomic::Ordering::Relaxed);
        for (host, state) in [
            ("old.example.com", CheckState::Pending),
            ("hooks.example.com", CheckState::Ready),
        ] {
            service.note_github_delivery(piqueld_store::now_ms(), Some(host));
            let [_, webhook] = service.github_checks().await;
            assert_eq!(webhook.state, Some(state), "{host}: {webhook:?}");
        }
        (service.disable_github_webhook(piqueld_store::Actor::Daemon))
            .await
            .expect("push delivery turns off");
        let status = service.github().await.expect("the status loads");
        for status_code in [204, 0] {
            let found = (service.webhook_check(&status, Some(&answered(status_code)))).await;
            assert_eq!(found.state, Some(CheckState::Pending), "{found:?}");
        }
    }

    /// The checks repeat what the GitHub card's check just found without
    /// asking GitHub again, even after a delivery, until the answer is a
    /// minute old or the app changes.
    #[tokio::test]
    async fn the_github_check_reuses_a_recent_answer() {
        let directory = tempfile::tempdir().expect("the temp dir is created");
        let (service, _) = super::super::dns::tests::service(directory.path(), false).await;
        connect_app(&service, false).await;
        let [check, _] = service.github_checks().await;
        assert_eq!(check.state, Some(CheckState::Degraded), "{check:?}");

        for (age_ms, state) in [(60_000, CheckState::Degraded), (0, CheckState::Ready)] {
            let mut observed = service.github_observed.lock().await;
            let last = observed.as_mut().expect("the first check was kept");
            last.at_ms = piqueld_store::now_ms() - age_ms;
            last.answer = GithubAnswer::Checked(GithubCheck {
                installations: vec![piqueld_core::github::GithubInstallation {
                    account: "example".into(),
                    all_repositories: true,
                    push: false,
                    suspended: false,
                }],
                ..GithubCheck::default()
            });
            drop(observed);
            service.note_github_delivery(piqueld_store::now_ms(), None);
            let [check, _] = service.github_checks().await;
            assert_eq!(check.state, Some(state), "{age_ms}: {check:?}");
        }
        service.note_github_change();
        let [check, _] = service.github_checks().await;
        assert_eq!(check.state, Some(CheckState::Degraded), "{check:?}");
    }
}

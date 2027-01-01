//! The Cloudflare Tunnel: a `cloudflared` container on the gateway's edge
//! network that carries public routes' traffic in tunnel mode, so the host
//! publishes no ports. Cloudflare terminates TLS; `cloudflared` connects out
//! and forwards every request to the gateway's tunnel listener.
//!
//! Its configuration has one catch-all rule, so routes never touch Cloudflare.
//!
//! ```text
//! Cloudflare -> cloudflared -> http://<gateway>:8080 (public routes only)
//! ```
//!
//! It runs as the daemon's user with no capabilities and a read-only root, and
//! survives daemon restarts. Its files live under `<data_dir>/ingress/tunnel`,
//! mounted read-only:
//!
//! ```text
//! config.json         configuration, owned by piqueld
//! credentials.json    the tunnel's credentials (0600)
//! ```
//!
//! Changes are daemon-scoped journal actions; a container whose spec hash
//! differs is replaced.

use super::{CLOUDFLARED_IMAGE, Ingress};
use super::{IngressError, Result};
use piqueld_config::TunnelCredentials;
use piqueld_config::directories::PrivateFile;
use piqueld_core::Phase;
use piqueld_core::api::{PublicIngressStatus, PublicTraffic};
use piqueld_core::manifest::Visibility;
use serde_json::{Value, json};
use std::{path::PathBuf, sync::Arc};
use uuid::Uuid;

/// Port of the gateway's tunnel listener, never published on the host.
pub(super) const TUNNEL_PORT: u16 = 8080;
/// `cloudflared`'s metrics server, which serves `/ready` on the container's
/// loopback only, for its healthcheck.
const METRICS: &str = "127.0.0.1:2000";
/// Marks the container with a fingerprint of its credentials, so new
/// credentials replace the container.
const CREDENTIALS_LABEL: &str = "io.piqueld.ingress-tunnel-credentials";
/// Where the container reads its files.
const MOUNT: &str = "/etc/cloudflared";

/// The tunnel selected for public routes, which stays selected while it
/// can't run, so the host's ports stay closed.
pub(crate) struct Selected {
    /// Cloudflare tunnel ID.
    id: Uuid,
    /// The credentials it runs with, or why it doesn't run.
    connector: std::result::Result<TunnelCredentials, NotRunning>,
}

/// Why a selected tunnel doesn't run.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum NotRunning {
    /// Its credentials are unreadable, or key recovery removed them.
    CredentialsLost,
    /// The configuration file's `[ingress.tunnel] enabled = false`.
    Off,
}

impl NotRunning {
    /// Why public routes aren't served, and what serves them again.
    pub(crate) const fn message(self) -> &'static str {
        match self {
            Self::CredentialsLost => {
                "The connector credentials are unavailable. Restore the key or complete key recovery and replace the tunnel in Settings."
            }
            Self::Off => {
                "The configuration file turns the tunnel off, so public routes aren't served and ports 80 and 443 stay closed. Remove ingress.tunnel.enabled = false and restart piqueld, or switch to the ports."
            }
        }
    }
}

impl From<TunnelCredentials> for Selected {
    fn from(credentials: TunnelCredentials) -> Self {
        Self {
            id: credentials.id,
            connector: Ok(credentials),
        }
    }
}

impl Selected {
    /// The tunnel `id`, which doesn't run because of `reason`.
    pub(crate) const fn stopped(id: Uuid, reason: NotRunning) -> Self {
        Self {
            id,
            connector: Err(reason),
        }
    }

    /// The credentials it runs with, or `None` while it can't run.
    pub(crate) fn credentials(&self) -> Option<&TunnelCredentials> {
        self.connector.as_ref().ok()
    }

    /// The proxied DNS record target.
    pub(super) fn hostname(&self) -> String {
        TunnelCredentials::target(self.id)
    }

    /// Connection state until the gateway observes this selection.
    fn pending(&self) -> PublicIngressStatus {
        let message = match &self.connector {
            Ok(_) => Ingress::TUNNEL_STARTING,
            Err(reason) => reason.message(),
        };
        PublicIngressStatus::Tunnel {
            id: self.id.to_string(),
            connected: false,
            message: message.into(),
        }
    }
}

impl Ingress {
    /// Initial diagnostic for a connector awaiting its first gateway pass.
    pub(crate) const TUNNEL_STARTING: &'static str = "Waiting for the connector to start.";

    /// A snapshot of the current selection.
    pub(crate) fn tunnel(&self) -> Option<Arc<Selected>> {
        self.tunnel.read().clone()
    }

    /// Applies a stored choice, `None` for no tunnel, between gateway passes
    /// and wakes the gateway. While the gateway is on, its status is
    /// unreconciled until the next pass ends. Takes the gateway writer lock.
    pub(crate) async fn select_tunnel(&self, selected: Option<Selected>) {
        let _guard = self.update.lock().await;
        self.gateway_converged
            .store(false, std::sync::atomic::Ordering::SeqCst);
        let mut health = self.health.write().await;
        *self.tunnel.write() = selected.map(Arc::new);
        self.diagnostics.lock().clear_tunnel();
        health.public = self.public_pending();
        if health.enabled {
            health.pass = None;
            health.message = "The gateway is applying a change to how public routes arrive".into();
        }
        self.invalidate_probes(&mut health, |visibility| visibility == Visibility::Public);
        self.tunnel_changed.notify_one();
    }

    /// How public routes arrive until a gateway pass observes them: as the
    /// settings and the selected tunnel say, the tunnel not yet connected.
    pub(super) fn public_pending(&self) -> PublicIngressStatus {
        if !self.listeners.read().public {
            return PublicIngressStatus::Off;
        }
        self.tunnel()
            .map_or(PublicIngressStatus::Direct, |selected| selected.pending())
    }

    /// Bounded client used for Cloudflare API calls.
    pub(crate) fn cloudflare_http(&self) -> &reqwest::Client {
        self.certificates.dns.http()
    }

    /// The `cloudflared` container's name.
    pub(super) fn tunnel_name(&self) -> String {
        format!("{}-cloudflared", self.name)
    }

    /// `<data_dir>/ingress/tunnel`.
    fn tunnel_directory(&self) -> PathBuf {
        self.directory.join("tunnel")
    }

    /// `cloudflared`'s configuration, with a single catch-all rule to the
    /// gateway's tunnel listener. JSON is valid YAML, which `cloudflared` reads.
    ///
    /// ```text
    /// {"tunnel":"<id>","credentials-file":"/etc/cloudflared/credentials.json",
    ///  "metrics":"127.0.0.1:2000","ingress":[{"service":"http://<gateway>:8080"}]}
    /// ```
    pub(super) fn tunnel_configuration(&self, credentials: &TunnelCredentials) -> Value {
        json!({
            "tunnel":credentials.id.to_string(),
            "credentials-file":format!("{MOUNT}/credentials.json"),
            "metrics":METRICS,
            "ingress":[{"service":format!("http://{}:{TUNNEL_PORT}", self.name)}]
        })
    }

    /// Builds the hardened `cloudflared` container spec (see
    /// [`Self::managed_spec`]): no published ports, and its directory
    /// bind-mounted read-only. `--post-quantum` makes it offer Cloudflare
    /// only the hybrid post-quantum key agreement `X25519MLKEM768`, so it
    /// connects with it or not at all. Its healthcheck fails until a
    /// connection to Cloudflare is up; failures in the first 30 s are ignored
    /// while it connects, checked every 2 s. Like the gateway's, the spec's
    /// own hash is stored in `CONFIGURATION_LABEL` to detect drift.
    pub(super) fn tunnel_spec(&self, credentials: &TunnelCredentials) -> Value {
        let mut labels = self.labels();
        labels[CREDENTIALS_LABEL] = Self::fingerprint(&credentials.file).into();
        let mut spec = self.managed_spec(
            CLOUDFLARED_IMAGE,
            json!([
                "tunnel",
                "--config",
                format!("{MOUNT}/config.json"),
                "run",
                "--post-quantum"
            ]),
            json!([]),
            labels,
            json!([format!("{}:{MOUNT}:ro", self.tunnel_directory().display())]),
        );
        spec["Healthcheck"] = json!({
            "Test":["CMD","cloudflared","tunnel","--metrics",METRICS,"ready"],
            "Interval":10_000_000_000_u64,"Timeout":5_000_000_000_u64,"Retries":1,
            "StartPeriod":30_000_000_000_u64,"StartInterval":2_000_000_000_u64
        });
        Self::label_hash(&mut spec);
        spec
    }

    /// Ensures a running `cloudflared` matching the current spec while
    /// public traffic goes through the tunnel. Otherwise, removes a leftover
    /// container and its credentials. Runs after the gateway, whose edge
    /// network it joins.
    pub(super) async fn ensure_tunnel(&self) -> Result<()> {
        let name = self.tunnel_name();
        let selected = self
            .tunnel()
            .filter(|_| self.public_traffic() == PublicTraffic::Tunnel);
        let Some(credentials) = selected.as_ref().and_then(|tunnel| tunnel.credentials()) else {
            return self.remove_tunnel().await;
        };
        if !tokio::fs::try_exists(self.tunnel_directory().join("credentials.json")).await? {
            self.write_tunnel_files(credentials).await?;
        }
        self.ensure_container(
            &name,
            &self.tunnel_spec(credentials),
            Phase::IngressStartTunnel,
            self.prepare_tunnel(credentials),
        )
        .await
    }

    /// Removes the `cloudflared` container, if any, and its credentials,
    /// which go even if the container can't be removed.
    pub(super) async fn remove_tunnel(&self) -> Result<()> {
        let removed = self.remove_stale_container(&self.tunnel_name()).await;
        removed.and(self.remove_tunnel_credentials().await)
    }

    /// Removes the credentials written for `cloudflared`, whenever it is not
    /// meant to run.
    pub(super) async fn remove_tunnel_credentials(&self) -> Result<()> {
        PrivateFile::at(self.tunnel_directory().join("credentials.json"))
            .remove()
            .await
            .map_err(IngressError::RemoveTunnelCredentials)
    }

    /// Writes the tunnel's configuration and credentials, and pulls its image.
    async fn prepare_tunnel(&self, credentials: &TunnelCredentials) -> Result<()> {
        self.write_tunnel_files(credentials).await?;
        self.ensure_image(CLOUDFLARED_IMAGE).await
    }

    /// Writes the tunnel's configuration and credentials for `cloudflared`.
    async fn write_tunnel_files(&self, credentials: &TunnelCredentials) -> Result<()> {
        let directory = self.tunnel_directory();
        piqueld_config::directories::prepare_data_dir(&directory).await?;
        PrivateFile::at(directory.join("config.json"))
            .write(serde_json::to_vec(&self.tunnel_configuration(credentials))?)
            .await?;
        PrivateFile::at(directory.join("credentials.json"))
            .write(credentials.file.expose())
            .await?;
        Ok(())
    }

    /// How public routes arrive: not at all, directly, or through the
    /// tunnel with its connection state, and whether that tunnel is starting,
    /// which it no longer is once it exited and Docker restarted it.
    pub(super) async fn public_status(&self) -> (PublicIngressStatus, bool) {
        if self.public_traffic() == PublicTraffic::Off {
            return (PublicIngressStatus::Off, false);
        }
        let Some(selected) = self.tunnel() else {
            return (PublicIngressStatus::Direct, false);
        };
        if selected.credentials().is_none() {
            return (selected.pending(), false);
        }
        let health = self.tunnel_health().await;
        let starting = matches!(&health, Ok((health, 0)) if health == "starting");
        let (connected, message) = match health {
            Ok((health, _)) if health == "healthy" => (
                true,
                "cloudflared is connected to Cloudflare and forwards to the tunnel listener",
            ),
            Ok(_) if starting => (
                false,
                "cloudflared is starting and not connected to Cloudflare yet",
            ),
            Ok(_) => (
                false,
                "cloudflared is disconnected. Check the tunnel credentials and outbound UDP and TCP on port 7844. Private routes use Tailscale independently.",
            ),
            Err(error) => {
                log_error!(WARN, error, "cloudflared's state is unavailable");
                (
                    false,
                    "cloudflared is not running, or its state could not be read. See daemon logs for details.",
                )
            }
        };
        let status = PublicIngressStatus::Tunnel {
            id: selected.id.to_string(),
            connected,
            message: message.into(),
        };
        (status, starting)
    }

    /// Docker's health status of the running `cloudflared`, as Docker
    /// reports it, such as `starting`, `healthy` or `unhealthy`, and how often
    /// Docker restarted it after it exited, counted from its last start by
    /// piqueld or with the host. Fails when the container is missing, stopped,
    /// or has no health status.
    async fn tunnel_health(&self) -> Result<(String, u64)> {
        let container = self
            .named_container(&self.tunnel_name())
            .await?
            .ok_or(IngressError::CloudflaredMissing)?;
        if !Self::running(&container) {
            return Err(IngressError::CloudflaredStopped);
        }
        let health = container["State"]["Health"]["Status"]
            .as_str()
            .ok_or(IngressError::CloudflaredNoHealth)?;
        let restarts = container["RestartCount"].as_u64().unwrap_or_default();
        Ok((health.to_owned(), restarts))
    }
}

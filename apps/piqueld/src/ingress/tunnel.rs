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
use bollard::models::HealthStatusEnum;
use piqueld_config::TunnelCredentials;
use piqueld_config::directories::PrivateFile;
use piqueld_core::Phase;
use piqueld_core::api::PublicIngressStatus;
use serde_json::{Value, json};
use std::path::PathBuf;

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

impl Ingress {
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

    /// Ensures a running `cloudflared` matching the current spec. While the
    /// tunnel is disabled, removes a leftover container and its credentials.
    /// Runs after the gateway, whose edge network it joins.
    pub(super) async fn ensure_tunnel(&self) -> Result<()> {
        let name = self.tunnel_name();
        let Some(credentials) = &self.tunnel else {
            let removed = self.remove_stale_container(&name).await;
            return removed.and(self.remove_tunnel_credentials().await);
        };
        self.ensure_container(
            &name,
            &self.tunnel_spec(credentials),
            Phase::IngressStartTunnel,
            self.prepare_tunnel(credentials),
        )
        .await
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
        let directory = self.tunnel_directory();
        piqueld_config::directories::prepare_data_dir(&directory).await?;
        PrivateFile::at(directory.join("config.json"))
            .write(serde_json::to_vec(&self.tunnel_configuration(credentials))?)
            .await?;
        PrivateFile::at(directory.join("credentials.json"))
            .write(credentials.file.expose())
            .await?;
        self.ensure_image(CLOUDFLARED_IMAGE).await
    }

    /// How public routes arrive: directly, or through the tunnel with its
    /// connection state. When disabled, reports a stop only once the
    /// gateway pass confirms container removal.
    pub(super) async fn public_status(&self, stopped: bool) -> PublicIngressStatus {
        let Some(credentials) = &self.tunnel else {
            return PublicIngressStatus::Direct;
        };
        let (connected, message) = if self.enabled() {
            match self.tunnel_health().await {
                Ok(Some(HealthStatusEnum::HEALTHY)) => (
                    true,
                    "cloudflared is connected to Cloudflare and forwards to the tunnel listener",
                ),
                Ok(Some(HealthStatusEnum::STARTING)) => (
                    false,
                    "cloudflared is starting and not connected to Cloudflare yet",
                ),
                Ok(
                    Some(
                        HealthStatusEnum::EMPTY
                        | HealthStatusEnum::NONE
                        | HealthStatusEnum::UNHEALTHY,
                    )
                    | None,
                ) => (
                    false,
                    "cloudflared is not connected to Cloudflare. Check the tunnel credentials and outbound connectivity in daemon logs",
                ),
                Err(error) => {
                    log_error!(WARN, error, "cloudflared's state is unavailable");
                    (
                        false,
                        "cloudflared is not running, or its state could not be read. See daemon logs for details.",
                    )
                }
            }
        } else if stopped {
            (
                false,
                "Ingress is disabled in Settings; cloudflared is stopped",
            )
        } else {
            (
                false,
                "Stopping cloudflared is not confirmed. See ingress health",
            )
        };
        PublicIngressStatus::Tunnel {
            id: credentials.id.to_string(),
            connected,
            message: message.into(),
        }
    }

    /// Docker's health status of the running `cloudflared`, from its
    /// healthcheck: `starting`, `healthy` or `unhealthy`; `None` for a
    /// status Docker doesn't define.
    async fn tunnel_health(&self) -> Result<Option<HealthStatusEnum>> {
        let container = self
            .named_container(&self.tunnel_name())
            .await?
            .ok_or(IngressError::CloudflaredMissing)?;
        if !Self::running(&container) {
            return Err(IngressError::CloudflaredStopped);
        }
        container["State"]["Health"]["Status"]
            .as_str()
            .map(|status| status.parse().ok())
            .ok_or(IngressError::CloudflaredNoHealth)
    }
}

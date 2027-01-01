//! Short-lived, operator-facing explanations for failed container checks.
use super::GatewayHealth;
use piqueld_core::api::{IngressStatus, PublicIngressStatus};
use piqueld_docker::now_ns;

#[derive(Default)]
pub(super) struct Diagnostics {
    gateway: Finding,
    apps: Finding,
    tunnel: Finding,
}

#[derive(Default)]
struct Finding {
    at_ns: i64,
    message: Option<&'static str>,
}

impl Finding {
    fn record(&mut self, at_ns: i64, message: &'static str) {
        if at_ns > self.at_ns {
            self.at_ns = at_ns;
            self.message = Some(message);
        }
    }

    fn clear(&mut self) {
        self.at_ns = now_ns();
        self.message = None;
    }

    fn recent(&self) -> Option<&'static str> {
        const TWO_MINUTES_NS: i64 = 120_000_000_000;
        (0..TWO_MINUTES_NS)
            .contains(&now_ns().saturating_sub(self.at_ns))
            .then_some(self.message?)
    }
}

impl Diagnostics {
    pub(super) fn caddy(&mut self, at_ns: i64, line: &str) {
        if line.ends_with("open /config/caddy/autosave.json: permission denied") {
            self.gateway.record(at_ns, "Caddy cannot read /config/caddy/autosave.json. Check ownership and SELinux labels on ingress/config, ingress/data and ingress/control in piqueld's data directory.");
        }
    }

    pub(super) fn tailscale(&mut self, at_ns: i64, line: &str) {
        if line.ends_with("listen unix /run/tailscaled.sock: bind: permission denied") {
            self.apps.record(at_ns, "Tailscale cannot create its socket. Check write access and SELinux labels on ingress/tailscale/run and state, then restart the apps node container.");
        }
    }

    pub(super) fn cloudflared(&mut self, at_ns: i64, line: &str) {
        if line.contains("permission denied")
            && (line.contains("/etc/cloudflared/config.json")
                || line.contains("/etc/cloudflared/credentials.json"))
        {
            self.tunnel.record(at_ns, "Cloudflare Tunnel cannot read its configuration or credentials. Check ownership and SELinux labels on ingress/tunnel in piqueld's data directory. Keep both files private.");
        } else if line.contains("Unauthorized: Invalid tunnel secret") {
            self.tunnel.record(at_ns, "Cloudflare rejected the tunnel secret. Check that the selected tunnel still exists and its credentials match.");
        } else if line.contains("Failed to dial a quic connection")
            || line.contains("Unable to establish connection with Cloudflare edge")
        {
            self.tunnel.record(at_ns, "cloudflared could not reach Cloudflare. Check outbound UDP and TCP on port 7844. No inbound ports are needed.");
        }
    }

    pub(super) fn clear_tunnel(&mut self) {
        self.tunnel.clear();
    }

    /// Discards findings when a listener recovers or is disabled. Clears the
    /// apps node finding as soon as the node reports a state.
    pub(super) fn observe(&mut self, status: &IngressStatus) {
        if status.gateway || !status.enabled {
            self.gateway.clear();
        }
        if status.private.healthy || !status.private.enabled || !status.private.state.is_empty() {
            self.apps.clear();
        }
        if !matches!(
            status.public,
            PublicIngressStatus::Tunnel {
                connected: false,
                ..
            }
        ) {
            self.clear_tunnel();
        }
    }

    /// Adds recent causes to unavailable listeners without changing readiness.
    /// Leaves out the gateway's while `health` isn't reconciled.
    pub(super) fn explain(&self, health: &mut GatewayHealth) {
        let reconciled = health.reconciled();
        let status = &mut health.status;
        if reconciled
            && status.enabled
            && !status.gateway
            && let Some(message) = self.gateway.recent()
        {
            status.message = message.into();
            if status.private.enabled {
                status.private.message = message.into();
            }
        }
        if status.gateway
            && status.private.enabled
            && !status.private.healthy
            && status.private.state.is_empty()
            && let Some(message) = self.apps.recent()
        {
            status.private.message = message.into();
        }
        if let PublicIngressStatus::Tunnel {
            connected: false,
            message,
            ..
        } = &mut status.public
            && let Some(cause) = self.tunnel.recent()
        {
            *message = cause.into();
            if status.gateway {
                if !status.message.is_empty() {
                    status.message.push(' ');
                }
                status.message.push_str(cause);
            }
        }
    }
}

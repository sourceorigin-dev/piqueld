//! Builds the gateway configuration from deployed routes and reserved names.
use super::{Ingress, Result, haproxy::GatewayConfig};
use piqueld_core::{api::PublicTraffic, manifest::Hostname};
use piqueld_store::ingress::RoutingTable;

pub(super) const DASHBOARD_RESTARTING_HTML: &str = concat!(
    "<!doctype html>",
    "<html lang=\"en\">",
    "<head>",
    "<meta charset=\"utf-8\">",
    "<meta name=\"viewport\" content=\"width=device-width,initial-scale=1\">",
    "<meta http-equiv=\"refresh\" content=\"2\">",
    "<title>piqueld is restarting…</title>",
    "<style>",
    ":root{color-scheme:dark}",
    "*{box-sizing:border-box}",
    "body{margin:0;min-height:100vh;display:grid;place-items:center;padding:24px;",
    "background:#0b0b0e;color:#ececf1;",
    "font:14px/1.5 Inter,ui-sans-serif,system-ui,-apple-system,\"Segoe UI\",sans-serif}",
    "main{max-width:420px;width:100%;padding:24px;border:1px solid #24242b;",
    "border-radius:8px;background:#121216}",
    "h1{margin:0 0 8px;display:flex;align-items:center;gap:10px;",
    "font-size:16px;font-weight:600;letter-spacing:-.01em}",
    ".dot{width:8px;height:8px;border-radius:999px;background:#a78bfa;flex:none;",
    "animation:pulse 1.4s ease-in-out infinite}",
    "p{margin:0 0 16px;color:#b6b6bf}",
    "a{color:#a78bfa;text-decoration:none;font-size:13px;font-weight:500}",
    "a:hover{text-decoration:underline}",
    "@keyframes pulse{0%,100%{opacity:1}50%{opacity:.35}}",
    "@media(prefers-reduced-motion:reduce){.dot{animation:none}}",
    "</style>",
    "</head>",
    "<body>",
    "<main role=\"status\" aria-live=\"polite\">",
    "<h1><span class=\"dot\" aria-hidden=\"true\"></span>piqueld is restarting…</h1>",
    "<p>This usually takes a few seconds. This page will reload automatically once the daemon is back.</p>",
    "<a href=\"\">Reload now</a>",
    "</main>",
    "</body>",
    "</html>",
);

impl Ingress {
    /// The complete replacement configuration for `table`, with the private
    /// and tunnel listeners trusting only the edge network's subnets.
    /// Wildcards leave alone the exact hostnames of every route, stopped
    /// environments' included, which `table` omits.
    pub(super) async fn configuration(&self, table: &RoutingTable) -> Result<GatewayConfig> {
        let tunneled = self.public_traffic() == PublicTraffic::Tunnel;
        let edge = if self.node().is_some() || tunneled {
            Some(self.edge_subnets().await?)
        } else {
            None
        };
        let tunnel = edge.clone().filter(|_| tunneled);
        let proxies = self.node().and(edge);
        #[cfg(test)]
        let proxies = proxies.map(|mut proxies| {
            if self.private_port.is_some() {
                proxies.push("172.16.0.0/12".into());
            }
            proxies
        });
        let retained = self.store.routing_table().await?;
        let exact = self.exact_hostnames(&retained).await?;
        Ok(GatewayConfig::build(
            self,
            table,
            &exact,
            &self.public_certificates(&retained),
            proxies.as_deref(),
            tunnel.as_deref(),
        ))
    }

    /// Every exact hostname, served on this gateway or not, which wildcards
    /// leave alone: a private route's stays out of a public wildcard even
    /// while private ingress is off, and so do the installation's own
    /// hostnames (its website, dashboard and webhooks).
    pub(super) async fn exact_hostnames(&self, table: &RoutingTable) -> Result<Vec<Hostname>> {
        let mut exact = self.store.reserved_hostnames().await?;
        exact.extend(
            table
                .values()
                .flatten()
                .filter(|route| route.hostname.wildcard().is_none())
                .map(|route| route.hostname.domain()),
        );
        Ok(exact)
    }
}

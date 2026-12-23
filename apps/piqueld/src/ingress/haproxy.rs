//! `HAProxy` listeners, route selection and backend definitions.
use super::{
    DASHBOARD_SOCKET, Ingress, MCP_SOCKET, PROBE_PATH, WEBHOOK_SOCKET,
    certificates::CHALLENGE_SOCKET,
    node::{PRIVATE_HTTP_PORT, PRIVATE_HTTPS_PORT, TAILNET_RANGES},
    tunnel::TUNNEL_PORT,
};
use crate::{
    api::{WEBHOOK_BODY_LIMIT, http::MCP_HOST_PATHS},
    github::WEBHOOK_PATH,
};
use piqueld_core::{
    DockerServiceName,
    api::PublicTraffic,
    manifest::{Hostname, RouteHostname, RouteTarget, Visibility},
};
use piqueld_store::ingress::RoutingTable;
use std::collections::{BTreeMap, BTreeSet};
use zeroize::Zeroizing;

pub(super) const IMAGE: &str =
    "haproxy:3.4.9-alpine@sha256:8f7c50f006092838b784e8a959072202bcff7b79291074134d46d12859b5e66b";
const DEFAULTS: &str = "global
  stats socket /control/worker.sock mode 600 level user
  hard-stop-after 5m
defaults
  mode http
  timeout connect 5s
  timeout client 5m
  timeout server 5m
  timeout tunnel 1h
  timeout http-request 30s
resolvers docker
  nameserver dockerd 127.0.0.11:53
  hold valid 5s
  hold nx 1s
backend missing
  http-request return status 404";

const TRAFFIC_RING: &str = "ring traffic
  format raw
  maxlen 8192
  size 1048576
  timeout connect 1s
  timeout server 5s";

const TRAFFIC_LOG: &str = r#"  log ring@traffic len 8192 format raw local0
  log-format '{"ts":%[date]000000000,"duration_ms":%Ta,"size":%B,"status":%ST,"piqueld_environment":"%[var(txn.environment)]","piqueld_service":"%[var(txn.service)]","piqueld_hostname":"%[var(txn.hostname)]","request":{"client_ip":"%ci","method":"%[var(txn.method),json(utf8s)]","host":"%[var(txn.host),json(utf8s)]","uri":"%[var(txn.path),json(utf8s)]","headers":{"User-Agent":["%[var(txn.agent),json(utf8s)]"],"Sec-Fetch-Dest":["%[var(txn.destination),json(utf8s)]"],"Sec-Purpose":["%[var(txn.purpose),json(utf8s)]"],"Referer":["%[var(txn.referer),json(utf8s)]"]}},"resp_headers":{"Content-Type":["%[var(txn.content),json(utf8s)]"]}}'
  http-request set-var(txn.method) method
  http-request set-var(txn.path) path
  http-request set-var(txn.agent) req.hdr(user-agent)
  http-request set-var(txn.destination) req.hdr(sec-fetch-dest)
  http-request set-var(txn.purpose) req.hdr(sec-purpose)
  http-request set-var(txn.referer) req.hdr(referer)
  http-response set-var(txn.content) res.hdr(content-type)"#;

#[derive(Default, Clone)]
pub(super) struct GatewayConfig {
    pub(super) lines: Vec<String>,
    pub(super) certificates: BTreeMap<String, Zeroizing<String>>,
}

impl GatewayConfig {
    fn listener(
        &mut self,
        ingress: &Ingress,
        table: &RoutingTable,
        exact: &[Hostname],
        public: &BTreeSet<RouteHostname>,
        visibility: Visibility,
        edge: &[String],
    ) {
        let private = visibility == Visibility::Private;
        let tunnel = !private && ingress.public_traffic() == PublicTraffic::Tunnel;
        let name = if private {
            "private"
        } else if tunnel {
            "tunnel"
        } else {
            "public"
        };
        let mut routes = Vec::new();
        let mut backends = Vec::new();
        let mut hosts = BTreeSet::new();
        let mut known = Vec::new();
        let mut reserved = Vec::new();
        for host in exact {
            reserved.push(format!("  acl reserved var(txn.host) -m str {host}"));
        }
        let mut actions = Vec::new();
        for (id, entries) in table {
            for route in entries
                .iter()
                .filter(|r| r.visibility == visibility && r.target.serves_http())
            {
                let key = format!("{name}_{}", hosts.len());
                let host = &route.hostname;
                hosts.insert(host.clone());
                let condition = if let Some(parent) = host.wildcard() {
                    let suffix = parent.as_str().replace('.', "[.]");
                    known.push(format!(
                        "  acl {key} var(txn.host) -m reg ^[^.]+[.]{suffix}$"
                    ));
                    if reserved.is_empty() {
                        key.clone()
                    } else {
                        format!("{key} !reserved")
                    }
                } else {
                    known.push(format!("  acl {key} var(txn.host) -m str {host}"));
                    key.clone()
                };
                routes.push(format!("  use_backend {key} if {condition}"));
                backends.push(format!("backend {key}"));
                backends.push(format!("  http-request return status 200 content-type text/plain string {} if {{ path {PROBE_PATH} }}",ingress.instance_id));
                match &route.target {
                    RouteTarget::Service { service, port } => {
                        if ingress.counts_traffic() {
                            backends.push(format!(
                                "  http-request set-var(txn.environment) str({id})\n  http-request set-var(txn.service) str({service})\n  http-request set-var(txn.hostname) str({host})"
                            ));
                        }
                        let target = DockerServiceName::for_service(id, service);
                        backends.push(format!("  server app {target}:{port} resolvers docker init-addr \"$PIQUELD_INIT_ADDR\" resolve-prefer ipv4"));
                    }
                    RouteTarget::Redirect { redirect } => {
                        let base = redirect.to.as_str();
                        let location = if redirect.preserve_path {
                            format!("{}%[url]", Self::literal(base.trim_end_matches('/')))
                        } else {
                            Self::literal(base)
                        };
                        backends.push(format!(
                            "  http-request redirect location '{location}' code {}",
                            u16::from(redirect.status)
                        ));
                    }
                    RouteTarget::Tcp { .. } => continue,
                }
                actions.push(condition);
            }
        }
        let controls = if private {
            vec![(
                ingress.dashboard_hostname(),
                DASHBOARD_SOCKET,
                Vec::new(),
                0,
            )]
        } else {
            vec![
                (
                    ingress.webhook_hostname(),
                    WEBHOOK_SOCKET,
                    vec![WEBHOOK_PATH],
                    WEBHOOK_BODY_LIMIT,
                ),
                (
                    ingress.mcp_hostname(),
                    MCP_SOCKET,
                    MCP_HOST_PATHS.to_vec(),
                    piqueld_core::api::MAX_REQUEST_BODY_BYTES,
                ),
            ]
        };
        for (host, socket, paths, limit) in controls {
            let Some(host) = host else { continue };
            hosts.insert(RouteHostname::from(host.clone()));
            let key = format!("{name}_control_{}", hosts.len());
            known.push(format!("  acl {key} var(txn.host) -m str {host}"));
            actions.push(key.clone());
            if socket == DASHBOARD_SOCKET {
                routes.push(format!(
                    "  use_backend dashboard_html if {key} {{ req.hdr(accept) -m sub text/html }}"
                ));
                backends.push("backend dashboard_html".into());
                for status in [502, 503, 504] {
                    backends.push(format!("  http-error status {status} content-type text/html file /config/restarting.html hdr Retry-After 2 hdr Cache-Control no-store"));
                }
                backends.push(format!("  server daemon /control/{socket}"));
            }
            routes.push(format!("  use_backend {key} if {key}"));
            backends.push(format!("backend {key}"));
            if !paths.is_empty() {
                backends.push(format!(
                    "  http-request return status 404 unless {{ path {} }}",
                    paths.join(" ")
                ));
                backends.push(format!("  http-request deny deny_status 413 if {{ req.hdr_val(content-length) gt {limit} }}"));
            }
            backends.push(format!("  server daemon /control/{socket}"));
        }
        known.extend(reserved);
        let guards = if private {
            vec![
                format!(
                    "  tcp-request connection reject unless {{ src {} }}",
                    edge.join(" ")
                ),
                "  tcp-request connection expect-proxy layer4".into(),
                format!(
                    "  tcp-request session reject unless {{ src {} }}",
                    TAILNET_RANGES.join(" ")
                ),
            ]
        } else {
            Vec::new()
        };
        let hostname = "  http-request set-var(txn.host) req.hdr(host),host_only,lower";
        if !tunnel {
            let port = if private { PRIVATE_HTTP_PORT } else { 80 };
            self.lines
                .push(format!("frontend {name}_http\n  bind :::{port} v4v6"));
            self.lines.extend(guards.clone());
            self.lines.push(hostname.into());
            self.lines.extend(known.clone());
            if !private {
                for host in public {
                    self.lines.push(format!("  http-request set-var(txn.challenge) bool(true) if {{ var(txn.host) -m str {host} }} {{ path_beg /.well-known/acme-challenge/ }}"));
                }
            }
            for condition in actions {
                self.lines.push(format!("  http-request redirect location https://%[var(txn.host)]%[url] code 308 if {condition} !{{ var(txn.challenge) -m found }}"));
            }
            if private {
                self.lines.push("  default_backend missing".into());
            } else {
                self.lines.push(format!("  use_backend challenge if {{ var(txn.challenge) -m found }}\n  default_backend missing\nbackend challenge\n  server daemon /control/{CHALLENGE_SOCKET}"));
            }
        }
        self.lines.push(format!("frontend {name}"));
        if tunnel {
            self.lines.push(format!(
                "  bind :::{TUNNEL_PORT} v4v6\n  tcp-request connection reject unless {{ src {} }}",
                edge.join(" ")
            ));
            self.lines.push("  http-request set-src req.hdr_ip(Cf-Connecting-IP) if { req.hdr_ip(Cf-Connecting-IP) -m found }".into());
        } else {
            let port = if private { PRIVATE_HTTPS_PORT } else { 443 };
            let policy = if private {
                " ssl-min-ver TLSv1.3 curves X25519MLKEM768"
            } else {
                ""
            };
            self.lines.push(format!(
                "  bind :::{port} v4v6 ssl strict-sni alpn h2,http/1.1{policy}"
            ));
            let dns = hosts.difference(public).cloned().collect();
            let direct = hosts.intersection(public).cloned().collect();
            for (chain, key) in ingress.certificates.loaded(&dns, &direct) {
                let file = format!("{}.pem", Ingress::short_hash(chain.as_bytes()));
                self.certificates.insert(
                    file.clone(),
                    Zeroizing::new(format!("{chain}\n{}\n", key.as_str())),
                );
                self.lines.push(format!("  ssl-f-use crt /config/{file}"));
            }
            self.lines.extend(guards);
            self.lines.push("  http-request set-var(txn.sni) ssl_fc_sni,lower\n  http-request deny deny_status 421 unless { req.hdr(host),host_only,lower,strcmp(txn.sni) -m int 0 }".into());
        }
        self.lines.push(hostname.into());
        self.lines.push("  http-request set-header X-Forwarded-For %[src]\n  http-request set-header X-Forwarded-Host %[req.hdr(host)]\n  http-request set-header X-Forwarded-Proto https".into());
        if ingress.counts_traffic() {
            self.lines.push(TRAFFIC_LOG.into());
        }
        self.lines.extend(known);
        self.lines.extend(routes);
        self.lines.push("  default_backend missing".into());
        self.lines.extend(backends);
    }

    fn literal(url: &str) -> String {
        url.replace('%', "%%").replace('\'', "'\"'\"'")
    }

    pub(super) fn build(
        ingress: &Ingress,
        table: &RoutingTable,
        exact: &[Hostname],
        public: &BTreeSet<RouteHostname>,
        proxies: Option<&[String]>,
        tunnel: Option<&[String]>,
    ) -> Self {
        let mut config = Self::default();
        config.lines.push(DEFAULTS.into());
        if ingress.counts_traffic() {
            config.lines.push(format!(
                "{TRAFFIC_RING}\n  server daemon /control/{}",
                super::traffic::TRAFFIC_SOCKET
            ));
        }
        if ingress.public_traffic() != PublicTraffic::Off {
            config.listener(
                ingress,
                table,
                exact,
                public,
                Visibility::Public,
                tunnel.unwrap_or_default(),
            );
        }
        if let Some(edge) = proxies {
            config.listener(ingress, table, exact, public, Visibility::Private, edge);
        }
        if ingress.publishes() {
            ingress.tcp.read().configure(&mut config);
        }
        #[cfg(test)]
        if ingress.invalid_configuration {
            config.lines.push("invalid".into());
        }
        config
    }

    pub(super) fn render(&self) -> (String, String) {
        let body = self.lines.join("\n") + "\n";
        let mode = if body.contains("\nfrontend private\n") {
            "private"
        } else {
            "public"
        };
        let id = format!("{mode}-{}", Ingress::short_hash(body.as_bytes()));
        let config = body.replacen("global\n", &format!("global\n  description {id}\n"), 1);
        (id, config)
    }
}

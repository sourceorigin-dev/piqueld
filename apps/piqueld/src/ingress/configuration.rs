//! Builds Caddy's runtime JSON from the deployed routing table. The daemon loads
//! it through Caddy's private admin socket and persists it as the gateway's
//! autosave configuration. Each visibility has its own listener and routes:
//!
//! ```text
//! public, public_http    :443, :80 (published)         public routes
//! tunnel, not public     :8080 HTTP (not published)    public routes, from cloudflared
//! private, private_http  :8443, :8081 (not published)  private routes, :8443 over TLS 1.3 with X25519MLKEM768 alone
//! ```
//!
//! A hostname appears only on its own listener, and each HTTPS server's TLS
//! policy accepts only its own hostnames, so a forged Host or SNI gets a 404.
//! Private servers serve only tailnet client addresses, and only edge network
//! peers may set the client address with a PROXY header. In tunnel mode,
//! `cloudflared` forwards public routes to the `tunnel` server, which has no
//! certificates or redirects. Known hosts redirect HTTP to HTTPS, then proxy to
//! their service or answer with their redirect.

use super::Result;
use super::{
    ADMIN_SOCKET, DASHBOARD_SOCKET, Ingress, MCP_SOCKET, PROBE_PATH, WEBHOOK_SOCKET,
    certificates::CADDY_KEY_TYPE,
    node::{PRIVATE_HTTP_PORT, PRIVATE_HTTPS_PORT, TAILNET_RANGES},
    traffic::{ACCESS_LOGGER, TRAFFIC_SOCKET},
    tunnel::TUNNEL_PORT,
};
use crate::api::{WEBHOOK_BODY_LIMIT, http::MCP_HOST_PATHS};
use crate::github::WEBHOOK_PATH;
use piqueld_core::{
    DockerServiceName, EnvironmentId,
    api::PublicTraffic,
    manifest::{Hostname, RouteHostname, RouteTarget, ValidatedRoute, Visibility},
};
use piqueld_store::ingress::RoutingTable;
use serde_json::{Value, json};

/// How long a proxied stream, such as a WebSocket, stays open after a
/// configuration change, in nanoseconds: five minutes.
const STREAM_CLOSE_DELAY_NS: u64 = 300_000_000_000;

/// Lightweight auto-refreshing `503` page Caddy serves for the dashboard host
/// while `dashboard.sock` refuses connections during a daemon restart.
const DASHBOARD_RESTARTING_HTML: &str = concat!(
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

/// The routes of one listener, as Caddy route objects.
#[derive(Default)]
struct Listener {
    /// HTTPS routes: each host's probe endpoint and destination.
    https: Vec<Value>,
    /// HTTP routes redirecting each host to HTTPS.
    redirects: Vec<Value>,
    /// Hostnames, which the TLS connection policy accepts as SNI.
    hosts: Vec<RouteHostname>,
}

impl Ingress {
    /// Caddy's dial address for `socket` in the gateway's control mount.
    fn control_dial(socket: &str) -> String {
        format!("unix//control/{socket}")
    }

    /// The complete replacement configuration for `table`, with the private
    /// and tunnel listeners trusting only the edge network's subnets.
    /// Wildcards leave alone the exact hostnames of every route, stopped
    /// environments' included, which `table` omits.
    pub(super) async fn configuration(&self, table: &RoutingTable) -> Result<Value> {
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
        let exact = self
            .exact_hostnames(&self.store.routing_table().await?)
            .await?;
        Ok(self.build_configuration(table, &exact, proxies.as_deref(), tunnel.as_deref()))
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

    /// Produces the configuration, whose wildcards leave the `exact`
    /// hostnames alone (see [`Self::exact_hostnames`]). Private routes are served only when
    /// `proxies` gives the private listener's trusted PROXY sources. Public
    /// routes are served only while public traffic is on: on the tunnel
    /// listener, instead of ports 80/443, when `tunnel` gives the edge
    /// subnets `cloudflared` connects from. Exact-host
    /// routes enable automatic TLS without on-demand certificate issuance for
    /// arbitrary hosts, with P-384 keys; wildcards use DNS-01 certificates.
    ///
    /// Each route yields a probe handler, a reverse proxy, and an HTTP redirect
    /// on its listener; every server ends with a 404 fallback.
    ///
    /// ```text
    /// app.example.com -> reverse_proxy <swarm service name>:<port>
    /// http://app.example.com/x -> 308 https://app.example.com/x
    /// *.example.com, except exact hostnames -> reverse_proxy ...
    /// ```
    pub(super) fn build_configuration(
        &self,
        table: &RoutingTable,
        exact: &[Hostname],
        proxies: Option<&[String]>,
        tunnel: Option<&[String]>,
    ) -> Value {
        let counting = self.counts_traffic();
        let serves_public = self.public_traffic() != PublicTraffic::Off;
        let mut public = Listener::default();
        let mut private = Listener::default();
        let matcher = |host: &RouteHostname| {
            let covered: Vec<&Hostname> = exact.iter().filter(|name| host.matches(name)).collect();
            match host.wildcard() {
                Some(_) if !covered.is_empty() => json!({"host":[host],"not":[{"host":covered}]}),
                _ => json!({"host":[host]}),
            }
        };
        for (id, routes) in table {
            for route in routes {
                let listener = match route.visibility {
                    Visibility::Public if serves_public => &mut public,
                    Visibility::Private if proxies.is_some() => &mut private,
                    Visibility::Public | Visibility::Private => continue,
                };
                let host = matcher(&route.hostname);
                let mut probe = host.clone();
                probe["path"] = json!([PROBE_PATH]);
                let mut handle = Self::traffic_tags(counting, id, route);
                handle.push(Self::handler(id, route, tunnel.is_some()));
                listener.serve(&route.hostname, &host, [
                    json!({"match":[probe],"handle":[{"handler":"static_response","body":self.instance_id}],"terminal":true}),
                    json!({"match":[host],"handle":handle,"terminal":true}),
                ]);
            }
        }
        for (visibility, host, route) in self.control_routes(proxies.is_some()) {
            let listener = match visibility {
                Visibility::Public => &mut public,
                Visibility::Private => &mut private,
            };
            listener.serve(&host, &matcher(&host), [route]);
        }
        let mut servers = match tunnel {
            _ if !serves_public => json!({}),
            None => json!({
                "public":public.https_server(&[":443".into()]),
                "public_http":{"listen":[":80"],"routes":public.http_routes()}
            }),
            Some(edge) => json!({"tunnel":public.tunnel_server(edge)}),
        };
        if let Some(proxies) = proxies {
            let wrapper =
                json!({"wrapper":"proxy_protocol","allow":proxies,"fallback_policy":"ignore"});
            let tailnet = json!({"ranges":TAILNET_RANGES});
            let mut https = private.https_server(&[format!(":{PRIVATE_HTTPS_PORT}")]);
            let policy = &mut https["tls_connection_policies"][0];
            policy["match"]["remote_ip"] = tailnet.clone();
            policy["protocol_min"] = json!("tls1.3");
            policy["curves"] = json!(["x25519mlkem768"]);
            https["listener_wrappers"] = json!([wrapper, {"wrapper":"tls"}]);
            https["automatic_https"] = json!({"disable":true});
            if let Some(dashboard) = self.dashboard_hostname() {
                https["errors"] = json!({"routes":[Self::dashboard_restarting_route(dashboard)]});
            }
            servers["private"] = https;
            let mut redirects = private.http_routes();
            redirects.insert(0, Listener::refuse_others(&tailnet));
            servers["private_http"] = json!({
                "listen":[format!(":{PRIVATE_HTTP_PORT}")],"listener_wrappers":[wrapper],
                "routes":redirects,"automatic_https":{"disable":true}
            });
        }
        let mut configuration = json!({
            "admin":{"listen":Self::control_dial(ADMIN_SOCKET)},
            "apps":{"http":{"servers":servers}}
        });
        if counting {
            Self::log_traffic(&mut configuration);
        }
        let pems = self.certificates.loaded(&self.certified_hostnames(table));
        if !pems.is_empty() {
            configuration["apps"]["tls"]["certificates"]["load_pem"] = pems
                .into_iter()
                .map(|(certificate, key)| json!({"certificate":certificate,"key":key.as_str()}))
                .collect();
        }
        configuration["apps"]["tls"]["automation"] =
            json!({"policies":[{"key_type":CADDY_KEY_TYPE}]});
        #[cfg(test)]
        if let Some(issuer) = &self.issuer {
            configuration["apps"]["tls"]["automation"]["policies"][0]["issuers"] = json!([issuer]);
        }
        configuration
    }
    /// The routes to the daemon's own sockets, with the listener each goes
    /// on: webhooks and MCP on the public one, the dashboard on the private
    /// one when `private` serves.
    fn control_routes(&self, private: bool) -> Vec<(Visibility, RouteHostname, Value)> {
        let mut routes = Vec::new();
        if let Some(host) = self.webhook_hostname() {
            let host = RouteHostname::from(host.clone());
            let route = json!({
                "match":[{"host":[host],"path":[WEBHOOK_PATH]}],
                "handle":[
                    {"handler":"request_body","max_size":WEBHOOK_BODY_LIMIT},
                    {"handler":"reverse_proxy","upstreams":[{"dial":Self::control_dial(WEBHOOK_SOCKET)}]}
                ],
                "terminal":true
            });
            routes.push((Visibility::Public, host, route));
        }
        if let Some(host) = self.mcp_hostname() {
            let host = RouteHostname::from(host.clone());
            let route = json!({
                "match":[{"host":[host],"path":MCP_HOST_PATHS}],
                "handle":[
                    {"handler":"request_body","max_size":piqueld_core::api::MAX_REQUEST_BODY_BYTES},
                    {
                        "handler":"reverse_proxy",
                        "upstreams":[{"dial":Self::control_dial(MCP_SOCKET)}],
                        "headers":{"request":{"set":{"X-Forwarded-For":["{http.vars.client_ip}"]}}}
                    }
                ],
                "terminal":true
            });
            routes.push((Visibility::Public, host, route));
        }
        if let Some(host) = self.dashboard_hostname().filter(|_| private) {
            let host = RouteHostname::from(host.clone());
            let route = json!({
                "match":[{"host":[host]}],
                "handle":[{
                    "handler":"reverse_proxy",
                    "upstreams":[{"dial":Self::control_dial(DASHBOARD_SOCKET)}],
                    "headers":{"request":{"set":{"X-Forwarded-For":["{http.request.remote.host}"]}}},
                    "stream_close_delay":STREAM_CLOSE_DELAY_NS
                }],
                "terminal":true
            });
            routes.push((Visibility::Private, host, route));
        }
        routes
    }
    /// Error route on the private server for page loads of `dashboard`, those
    /// that accept HTML, while `dashboard.sock` refuses connections during a
    /// restart: serves a lightweight auto-refreshing `503` page. API calls
    /// and other requests that don't accept HTML keep the upstream error.
    fn dashboard_restarting_route(dashboard: &Hostname) -> Value {
        json!({
            "match":[{
                "host":[dashboard],
                "expression":"{http.error.status_code} in [502, 503, 504]",
                "header":{"Accept":["*text/html*"]}
            }],
            "handle":[{
                "handler":"static_response",
                "status_code":503,
                "headers":{
                    "Content-Type":["text/html; charset=utf-8"],
                    "Retry-After":["2"],
                    "Cache-Control":["no-store"]
                },
                "body":DASHBOARD_RESTARTING_HTML
            }],
            "terminal":true
        })
    }

    /// Makes `configuration`'s HTTPS and tunnel servers log each request to
    /// the daemon's traffic socket, for it to count. Times and
    /// durations are integers, in ns. Caddy dials the socket again at most
    /// every 10 seconds once it fails, such as while the daemon restarts,
    /// writing to its output meanwhile, and starts without it rather than
    /// refusing the configuration.
    fn log_traffic(configuration: &mut Value) {
        let servers = &mut configuration["apps"]["http"]["servers"];
        for server in ["public", "tunnel", "private"] {
            if let Some(server) = servers.get_mut(server) {
                server["logs"] = json!({"default_logger_name":"traffic"});
            }
        }
        configuration["logging"] = json!({"logs":{
            "default":{"exclude":[ACCESS_LOGGER]},
            "traffic":{
                "writer":{"output":"net","address":Self::control_dial(TRAFFIC_SOCKET),"soft_start":true},
                "encoder":{"format":"json","time_format":"unix_nano","duration_format":"nano"},
                "include":[ACCESS_LOGGER]
            }
        }});
    }

    /// Handlers tagging the access log line of each request `route` of
    /// environment `id` proxies, while the daemon is `counting` traffic:
    /// requests to redirects aren't counted.
    fn traffic_tags(counting: bool, id: &EnvironmentId, route: &ValidatedRoute) -> Vec<Value> {
        match &route.target {
            RouteTarget::Service { service, .. } if counting => [
                ("piqueld_environment", id.to_string()),
                ("piqueld_service", service.to_string()),
                ("piqueld_hostname", route.hostname.to_string()),
            ]
            .into_iter()
            .map(|(key, value)| json!({"handler":"log_append","key":key,"value":value}))
            .collect(),
            RouteTarget::Service { .. } | RouteTarget::Redirect { .. } => Vec::new(),
        }
    }

    /// What serves `route` of environment `id`: a reverse proxy to its Swarm
    /// service, or its redirect. `tunnel` says whether public routes arrive
    /// through the Cloudflare Tunnel.
    fn handler(id: &EnvironmentId, route: &ValidatedRoute, tunnel: bool) -> Value {
        match &route.target {
            RouteTarget::Service { service, port } => {
                let mut proxy = json!({
                    "handler":"reverse_proxy",
                    "upstreams":[{"dial":format!("{}:{port}", DockerServiceName::for_service(id,service))}],
                    "transport":{"protocol":"http","versions":["1.1"]},
                    "stream_close_delay":STREAM_CLOSE_DELAY_NS
                });
                if tunnel && route.visibility == Visibility::Public {
                    proxy["headers"] = json!({"request":{"set":{
                        "X-Forwarded-For":["{http.vars.client_ip}"],
                        "X-Forwarded-Proto":["https"],
                        "X-Forwarded-Host":["{http.request.hostport}"]
                    }}});
                }
                proxy
            }
            RouteTarget::Redirect { redirect } => json!({
                "handler":"static_response",
                "status_code":u16::from(redirect.status),
                "headers":{"Location":[redirect.location()]}
            }),
        }
    }
}

impl Listener {
    /// An HTTPS server on `listen` that completes TLS only for this listener's
    /// hostnames, even with no hostnames at all. Caddy obtains no certificate
    /// for wildcards, which only DNS-01 can prove, and still manages exact
    /// hostnames that a loaded DNS-01 wildcard certificate covers, so they
    /// never depend on it.
    fn https_server(&self, listen: &[String]) -> Value {
        let mut routes = self.https.clone();
        routes.push(Self::not_found());
        let wildcards: Vec<&RouteHostname> = self
            .hosts
            .iter()
            .filter(|host| host.wildcard().is_some())
            .collect();
        json!({
            "protocols":["h1","h2"],"listen":listen,"routes":routes,"strict_sni_host":true,
            "tls_connection_policies":[{"match":{"sni":self.hosts}}],
            "automatic_https":{
                "disable_redirects":true,"skip_certificates":wildcards,"ignore_loaded_certificates":true
            }
        })
    }

    /// The plain HTTP server `cloudflared` forwards public routes to. Peers
    /// outside `edge`, such as applications on networks attached to the
    /// gateway, are refused, so only edge peers can set `Cf-Connecting-IP`.
    fn tunnel_server(&self, edge: &[String]) -> Value {
        let mut routes = vec![Self::refuse_others(&json!({"ranges":edge}))];
        routes.extend(self.https.iter().cloned());
        routes.push(Self::not_found());
        json!({
            "listen":[format!(":{TUNNEL_PORT}")],"routes":routes,
            "automatic_https":{"disable":true},
            "trusted_proxies":{"source":"static","ranges":edge},
            "client_ip_headers":["Cf-Connecting-IP"]
        })
    }

    /// Serves `host` with its HTTPS `routes`, and redirects its HTTP
    /// requests, those `matcher` matches, to HTTPS.
    fn serve(
        &mut self,
        host: &RouteHostname,
        matcher: &Value,
        routes: impl IntoIterator<Item = Value>,
    ) {
        self.hosts.push(host.clone());
        self.https.extend(routes);
        self.redirects.push(json!({"match":[matcher],"handle":[{"handler":"static_response","status_code":308,"headers":{"Location":["https://{http.request.host}{http.request.uri}"]}}],"terminal":true}));
    }

    /// Aborts connections whose peer is outside `remote_ip`'s ranges.
    fn refuse_others(remote_ip: &Value) -> Value {
        json!({"match":[{"not":[{"remote_ip":remote_ip}]}],"handle":[{"handler":"static_response","abort":true}],"terminal":true})
    }

    /// This listener's HTTP → HTTPS redirects, then the 404 fallback.
    fn http_routes(&self) -> Vec<Value> {
        let mut routes = self.redirects.clone();
        routes.push(Self::not_found());
        routes
    }

    /// The response of the 404 fallback: a terminal static response.
    fn not_found() -> Value {
        json!({"handle":[{"handler":"static_response","status_code":404}],"terminal":true})
    }
}

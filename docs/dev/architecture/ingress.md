# Ingress

This page describes how piqueld's managed ingress works, for people changing
`apps/piqueld/src/ingress`, `crates/piqueld-config/src/dns` or the route handling around
them. The user guide's [networking pages](../../user/networking/routes.md)
describe what users see and do.

Ingress is designed for a single-node installation used by one trusted person
or team. Applications own routes by hostname, exact or wildcard; the
installation owns the listeners, the certificate storage, and the containers
below.

## Components

`Ingress` (`ingress/mod.rs`) serializes every gateway change behind one writer
lock. The gateway loop wakes on changes to the ingress settings. It takes
both listener switches under this lock so network validation and the
private listener use the same configuration. The traffic socket stays
bound across switches. The manager runs six loops until shutdown.

| Loop | Period | Does |
| --- | --- | --- |
| `run_tailnet_services` | 10 s | Checks OAuth credentials, joins the apps node and reconciles Services. |
| `run_gateway` | 10 s | Converges the gateway, the apps node and `cloudflared` with the routing table, updates health, relays container logs. |
| `run_probes` | 15 s | Probes each route the gateway acknowledged, up to four at once. |
| `run_certificates` | 1 min | Issues and renews [DNS-01 certificates](#dns-01-certificates). |
| `run_records` | 10 s | Reconciles [managed DNS records](#managed-dns-records), when a provider sets `manage_records`. |
| `run_availability` | 15 s | Repeats the latest gateway pass's availability to the `ingress_unavailable` condition, however long passes take. |

Deployments call `Ingress::apply` under the same lock; see
[ingress coordination](docker-reconciliation.md#ingress-coordination) for how
route changes fit into a rollout.

piqueld pins up to three containers by version and digest. The image pins
are `haproxy::IMAGE`, `TAILSCALE_IMAGE` and `CLOUDFLARED_IMAGE` in the
`ingress` module. Changing a pin replaces the corresponding container:

- the HAProxy **gateway**, `piqueld-ingress-<16 hex digits of the instance ID's SHA-256>`;
- the **apps tailnet node**, `<gateway>-tailscale`, while `[ingress.private]`
  is enabled;
- **`cloudflared`**, `<gateway>-cloudflared`, while tunnel mode is
  selected.

All three run as the daemon's UID and GID. They drop every capability and
set `no-new-privileges`. Their root filesystem is read-only. Their `local` logs
are capped at 10 MB × 3. Their `unless-stopped` restart policy keeps them
running across daemon restarts. HAProxy alone adds `NET_BIND_SERVICE` and sets
`net.ipv4.ip_unprivileged_port_start=0`, to bind ports 80 and 443. HAProxy and
the apps node get a 16 MiB `noexec,nosuid` tmpfs on `/tmp`. No container gets
the Docker socket or the daemon's API socket or database.

Each container's spec hash is stored in the `io.piqueld.ingress-configuration`
label; a container whose hash differs is replaced. A matching hash is not
trusted alone: the image, user, command, binds, capabilities, sysctls, tmpfs,
network, ports and environment are checked again, and privileged containers
are refused.

## Listeners

HAProxy runs one server per listener, each with its own routes
(`ingress/configuration.rs`). Routes only target application services; the
daemon's website and API reach the gateway only through the
[webhook, MCP and dashboard sockets](#webhook-mcp-and-dashboard-sockets). Of the
containers here, only the gateway publishes ports, and only the public
listener's. In tunnel mode the gateway publishes none. See also
[Published ports](docker-reconciliation.md#published-ports).

### Public TCP listeners

With public ingress on the host, `Store::gateway_ports` matches grants
against the ready destinations of running, permanent environments.
The controller updates `environments.ready_ports_json` in the same
transaction as the resolved target. While a rollout is still converging,
it drops removed ports and retains the previous destinations for ports
that remain declared. Both sets of backends keep their ingress attachments
through cutover. Once the new services are ready, the controller updates
the gateway and replans the attachments to release the old destinations.
Revoking a grant takes effect independently of the rollout.

Each pass verifies the environment's ingress network before adding its HAProxy
listener and Docker binding. HAProxy uses separate IPv4 and IPv6 sockets
and connects to the Swarm service on the verified network.

By default HAProxy forwards the byte stream unchanged. With
`proxy_protocol = true` it prepends a PROXY v2 header from the connecting
socket. Public listeners never accept client-supplied headers as identity.
The application handles TLS in either mode. Listener changes replace the
gateway container. Backend changes use the same reload as HTTP.
Before updating the gateway, piqueld marks the active TCP mappings
unconfirmed. It confirms them once the worker and startup file
match the expected configuration or the gateway stops. After a
restart, failure or cancellation, a rollout checks both the startup file
(`active.cfg`) and the staged configuration (`candidate.cfg`) for listeners
missing from memory before skipping a gateway update. A worker can load
a new listener before piqueld receives the reload response.
Before replacement, piqueld withdraws revoked listeners and any listener
whose destination or PROXY mode changed. A rollback can keep an unchanged
mapping open, but cannot send traffic to a superseded backend.
Before restarting the old gateway, recovery checks the saved listeners
against the current grants and destinations again. A restored gateway can
start with its previous worker ID or, during an upgrade, with Caddy.
The ports report keeps
only mappings present in the restored configuration, even when recovery
leaves the file unchanged. Both recovery and local withdrawal exclude
listeners rejected by the current network check.
If Docker fails first, piqueld can still withdraw listeners through the local
HAProxy sockets when the worker matches the startup or staged configuration.
If it cannot confirm the worker or reach the sockets, it reports the error
and retries on the next pass.

Host ports 8081 and 8443 map to 2377 and 7946 inside the container to avoid
the private HTTP and HTTPS listeners. These two Swarm ports cannot be granted
on the host.

| Servers | Listen on | Serve |
| --- | --- | --- |
| `public` (HTTPS), `public_http` | `:443` and `:80`, published on every host address | public routes, the webhook hostname |
| `tunnel` (plain HTTP), instead of both | `:8080`, not published | the same, from `cloudflared` |
| `private` (HTTPS), `private_http` | `:8443` and `:8081`, not published | private routes, the dashboard hostname |

- Each HTTPS frontend loads its own certificates and uses `strict-sni`.
  Requests with a Host different from the negotiated SNI get 421. A
  wildcard backend excludes exact names reserved on either listener.
- The private frontend requires TLS 1.3 and `X25519MLKEM768`. It accepts
  PROXY headers only from edge peers, then checks the reported client
  against the tailnet ranges. The public frontend accepts TLS 1.2 as well.
- Each route serves the probe endpoint, `/.well-known/piqueld-ingress`, which
  returns the instance ID, then its handler. Every server ends with a 404.
- Known hosts redirect HTTP to HTTPS with a 308. Unknown HTTP hosts get a 404,
  and unknown TLS names no certificate.
- Services use HTTP/1.1 upstream. HAProxy drains active connections on
  reload for up to five minutes (`hard-stop-after`).
- piqueld orders certificates for exact public routes, webhooks and MCP
  through HTTP-01 in direct mode. The port 80 listener forwards challenge
  requests for those names to `control/acme.sock` before redirecting HTTP.
  Stopped environments retain the challenge path while ordinary requests
  stay blocked. Only the active order's hostname and token receive its key authorization.
  The socket listener closes when validation completes or is cancelled.
- Private domains and public wildcards use DNS-01. Both ACME methods use
  the configured account and generate a fresh ECDSA P-384 key per order.
  The gateway loads the saved chains and keys with automatic HTTPS disabled.
  At startup piqueld also reads unexpired exact certificates from the old
  Caddy store when the sole name and key match and no daemon bundle exists.
  Renewal writes the replacement to piqueld’s certificate directory.
- A wildcard host matches every name one label below its parent, except the
  exact hostnames of any listener and the installation's own: exact routes,
  and every hostname in `installation_hostnames` (the website, dashboard and
  webhook hostnames). A private route's name therefore stays out of a public
  wildcard even while private traffic is off.

The gateway runs while public or private traffic, the `ingress.public` and
`ingress.private` settings, is on (`IngressSettings::serves`). How public
traffic arrives (`Ingress::public_traffic`) is off, direct or tunnel: direct
publishes ports 80 and 443, and a selected tunnel keeps them closed even
without its credentials. The public servers, the webhook and MCP hostnames
exist only while it isn't off; with private traffic alone the gateway
publishes no port and serves only the private servers.

The private servers exist only while private traffic is on, and private
routes never fall back to the public listener. Application networks are
attached to the gateway, so applications can connect to the private listener
too. It therefore completes TLS, and answers HTTP, only for tailnet client
addresses (`100.64.0.0/10`, `fd7a:115c:a1e0::/48`). Only peers on the edge
network may set the client address with a PROXY protocol header
(`tcp-request connection expect-proxy`). Other connections are rejected.

An ingress network overlapping the tailnet ranges would let its containers pass
for tailnet clients. While the private listener is configured, the gateway
therefore checks each ingress network's subnets before attaching it. An
overlapping network withdraws all of that environment's routes, so the network
is detached even if it was attached before. Its deployment fails with `ingress
network subnet <subnet> overlaps the tailnet ranges the private listener
trusts; …`, and other environments are unaffected. A network with no subnet
fails the check too, and is handled like an unavailable one
(`Ingress::prepare_routes`): its environment keeps those of its accepted routes
whose listeners are still desired, or loses them all while the gateway switches
between direct and tunnel mode, and the backstop below detaches the network.
As a backstop, any attached network that isn't
verified this pass and whose subnets overlap the tailnet ranges or are unknown
is detached before HAProxy loads a configuration or starts, even if its
environment's routes are retained.

## Networks

- The **edge network** is a non-internal bridge named like the gateway, with
  Docker gateway priority 1. It gives the gateway outbound DNS, and
  is the default network of the apps node and the only one of `cloudflared`. The host reaches it
  too, through the bridge's gateway address, which the private probe uses.
- Each environment with a routed service has a dedicated attachable **ingress
  overlay**, separate from other environments and private backend networks.
  Redirects alone require no overlay. HAProxy joins overlays live with gateway
  priority 0, so attaching one doesn't replace the container. Docker Engine 28
  and API 1.48 are required for that priority; `ensure_gateway` checks the
  version, so only an enabled gateway needs it.

The gateway is trusted across all the environments it serves. HAProxy joins
an environment's overlay only for HTTP backends or public TCP listeners.
For private `tcp_ports`, the apps node joins the verified overlay.

A failed Docker inspection keeps only TCP forwards whose service, listener,
target and PROXY mode still match the staged route. If a gateway update or
node replacement fails, piqueld can still remove obsolete TCP forwards from
the running node's configuration once it knows the tailnet.
When private traffic is disabled, piqueld removes all application TCP
forwards from the file even if Docker cannot stop the node.
A missing or invalid overlay withdraws TCP forwards
and leaves their routes pending. A mixed route keeps its HTTP forwards and
Service unless the network overlaps the tailnet or the gateway switches mode.
The node verifies all attachments before replacing its container.
Only the matching Service in `serve.json` gets
the extra forwards to the Swarm service name. A mapping ending in `+proxy`
prepends a PROXY v2 header with the tailnet client address. Other mappings
carry the original byte stream. Changing the port list triggers a Service
API update.

## Client addresses

Backends receive connections from the gateway, not from clients. HAProxy
replaces any client-supplied `X-Forwarded-For` with the address it accepted
the connection from, and sets `X-Forwarded-Proto` and `X-Forwarded-Host`.

Every service a proxied route targets receives `PIQUELD_INGRESS_PROXIES`, while
ingress is enabled: the comma-separated CIDRs of its environment's ingress
network, such as `10.0.3.0/24`. Manifests can't set the variable, and it is
hidden from the observed environment. It follows the network: piqueld updates
services if the network is recreated, and treats a modified value as drift.

Only the gateway, Swarm's load balancer for that network, and the
environment's routed services are attached to the ingress network. A forwarded
header from that range was therefore set by HAProxy or by the application
itself: trusting the range also trusts every routed service and replica, and a
compromised one could forge client addresses. Private networks use different
ranges, so services outside the ingress network can't. Requests reaching HAProxy
through Docker's userland proxy, such as IPv6 to an IPv4-only bridge, appear to
come from the bridge's gateway. New edge bridges enable IPv6 so a routed
client can reach the gateway without address-family translation. Existing
bridges keep their original configuration until ingress is fully disabled.
Swarm service networks remain IPv4-only.

On the private listener, the client address is the tailnet address from the
apps node's PROXY header. On the tunnel listener, it is `Cf-Connecting-IP`,
trusted only from the edge network; tunnel routes set `X-Forwarded-For` to it,
`X-Forwarded-Proto` to `https`, and `X-Forwarded-Host` to the requested host.

## Configuration changes and replacement

The gateway copies `ingress/config/haproxy/active.cfg` and starts from
`control/current.cfg` without contacting piqueld. The daemon saves the
candidate in the read-only mount as `candidate.cfg`, writes the same
configuration to `control/current.cfg` and asks the master to reload over
`control/master.sock`. It checks the configuration identifier through the
worker's read-only `control/worker.sock` before updating `active.cfg`.
If a reload succeeds and the write is interrupted, the next pass repairs
the startup file without reloading the worker again. Before reusing
`candidate.cfg` for another update, piqueld saves it as `active.cfg`
if the worker confirms it is serving that candidate.

When withdrawing TCP listeners, piqueld instead keeps a copy of the
worker's configuration in `candidate.cfg` and writes the reduced set
to `active.cfg` before asking for a reload. A restart can then use the
reduced set even if the reload response is lost. If the worker still
serves a retired mapping, piqueld retries the withdrawal before reusing
`candidate.cfg` for another update. Before retrying, piqueld checks the
worker's configuration and updates the inventory for each port. A failed
retry leaves already withdrawn mappings out of the inventory and keeps
the destinations the worker still serves. A successful retry removes the
remaining retired mappings.

The gateway mounts the startup configuration and certificate bundles read-only.
Ordinary configuration changes preserve listener availability. HTTP clients
must handle idle connections closing during a reload; active HTTP/2 streams and
WebSockets are covered by tests. This is not blue-green application deployment.

A spec change replaces the container:

1. Pull the pinned image if it is missing, in its own `ingress_pull_image`
   action, within 3 minutes.
2. Validate `validation.cfg` with that image (`haproxy -c` in a throwaway
   container). Validation leaves the last reload candidate intact.
3. Create `<gateway>-next` and attach its networks while the old gateway still
   serves.
4. Save `rollback.cfg`, stop the old gateway and rename it
   `<gateway>-previous`, then start the new one.

Validation, startup and certificate cleanup use one configuration snapshot.
A certificate renewed during cutover takes effect on the next configuration
pass. A failed start restores the old gateway. An empty rollback file means
there was no HAProxy startup file, so piqueld removes the new one before
restarting Caddy. The daemon keeps a legacy Caddy rollback marker until
the restored gateway starts, so it can retry an interrupted rename or start.
The next pass recovers an interrupted replacement.
Replacement briefly interrupts the shared ports, and Docker outages can
delay recovery.

A missing or conflicting application network retains that application's
accepted destinations and keeps its new destinations from being applied.
Explicit withdrawals still proceed, and healthy applications update
independently. The gateway never attaches an unverified network. Health
reports the degraded state, and logs name the application and network to
repair. If a gateway upgrade is also pending, replacement waits until those
networks are repaired or their routes withdrawn; the running gateway keeps its
attachments and keeps applying other route changes meanwhile.

Switching between direct and tunnel mode changes the spec, but is not deferred
like an upgrade, since the old gateway can't serve the other mode's listeners.
The new gateway can't attach an unverified network either, so during a switch
from a running or stopped gateway `prepare_routes` withdraws the routes of
every application whose network failed, as for a tailnet overlap, and the switch goes ahead. That application
shows in the degraded health and its `Ingress::apply` fails; the others keep
deploying. `replace_gateway` still refuses a switch over a retained route
lacking a verified network, which only a caller skipping `prepare_routes`
could pass.

Gateway requests don't hold the controller's global Docker mutation lock, so
deployments without routes proceed while routing waits.

## The apps tailnet node

Private traffic arrives through a second tailnet node, separate from the
daemon's own `[tailscale]` node (`tailnet/`): that one terminates TLS itself
and must not depend on Docker, while this one passes TLS through to HAProxy
intact. A separate node also gets its own ACLs and tags.

The node (`ingress/node.rs`) runs `containerboot` on the edge network
and the ingress overlays for private TCP,
with userspace networking (`TS_USERSPACE=true`), `TS_ACCEPT_DNS=false`,
`TS_AUTH_ONCE=true` and `TS_BOOT_TIMEOUT=24h`. Its serve configuration, owned
by piqueld, forwards tailnet TCP 443 to `<gateway>:8443` and TCP 80 to
`<gateway>:8081`, with a PROXY v2 header:

```text
{"TCP":{"443":{"TCPForward":"<gateway>:8443","ProxyProtocol":2},"80":{"TCPForward":"<gateway>:8081","ProxyProtocol":2}}}
```

A private route on `<service>.<tailnet>.ts.net` names a Tailscale Service
(`RouteHostname::tailnet_service`). Each one in the node's tailnet adds the
same forwards under `"Services":{"svc:<service>":{"TCP":{…}}}`, and the node
advertises exactly those services (`AdvertiseServices` in its prefs, set
through the LocalAPI). Each gateway pass rewrites `serve.json`, which
`containerboot` reloads, and the prefs when either differs, in an
`ingress_configure_routes` action on the node. TLS still ends in HAProxy: the
certificate loop fetches each service's key pair from the node's LocalAPI
(`cert/<hostname>?type=pair`) instead of ordering it through DNS-01, stores it
like a DNS-01 certificate, and asks for a renewal with `min_validity` once a
third of its lifetime is left. Such routes have no DNS records, and their
check probes the private listener without resolving the hostname. When a
Tailscale OAuth client is configured (either stored encrypted in
`tailnet_services_api` through `/api/v1/system/tailnet-services` or pinned in
`[ingress.private.services]`), a separate loop (`ingress/tailnet_services.rs`)
creates each applied route's Service through
`/api/v2/tailnet/-/vip-services/<service>` with the route's TCP ports,
the configured tag and a `piqueld.dev/installation` annotation. Routes
that serve HTTPS also include `tcp:443` and `tcp:80`. Only for its
own Services, piqueld approves the apps node as host via
`/api/v2/tailnet/-/services/<service>/device/<id>/approved`. It tracks a Service in
`tailnet_services` before creating it, and deletes only Services carrying that
annotation once no route names them. Each change is journaled with
`ingress_tailnet_service_*` phases.

While the first ownership check is pending after a restart, the running node
keeps advertising a tracked, dedicated Service only if its existing forwards
still match the accepted route. A missing or unowned Service loses its
advertisement. New forwards wait for confirmed ownership.

When the apps node is in `NeedsLogin`
without a static `auth_key_file` and a tag is configured, the same loop mints a
short-lived single-use tagged auth key (`POST /api/v2/tailnet/-/keys`) and
passes it to `POST /localapi/v0/start`, then calls
`POST /localapi/v0/login-interactive` to begin registration. The next
LocalAPI status check reports when the node is running.

Its files live in `<data_dir>/ingress/tailscale`:

```text
state/                  node identity and preferences
run/tailscaled.sock     LocalAPI, read for status
config/serve.json       serve configuration
config/auth-key         first-login auth key (0600), when configured
```

The daemon reads `ingress.private.auth_key_file` at startup and writes it to
`config/auth-key`, which is removed when no key is configured. A fingerprint
of the key, in the `io.piqueld.ingress-auth-key` label, replaces the container
when the key changes. Later starts reuse the node state. The Services integration
exposes the pending apps-node login link only to settings managers. It
stays out of route diagnostics and readiness.

The node starts after the gateway has converged.
Its status comes from the LocalAPI's `/localapi/v0/status`: the backend state,
MagicDNS name and tailnet addresses. Changes are `ingress_start_tailnet`
journal actions, and the node is removed when ingress or `[ingress.private]`
is disabled. While its removal is unconfirmed, private routes report `failed`
rather than `disabled`. Its logs are relayed at debug level.

## Cloudflare Tunnel

The tunnel (`ingress/tunnel.rs`, `crates/piqueld-config/src/tunnel/mod.rs`) is
locally managed: piqueld generates `cloudflared`'s configuration with a single
catch-all rule to `http://<gateway>:8080`, so adding or removing routes never
touches Cloudflare, and hostnames the gateway doesn't know get HAProxy's 404.

The Cloudflare client in `piqueld-config` lists the owners of the token's
zones. For a new tunnel it generates 32 random bytes, sends the base64
secret with `config_src = "local"`, and uses the returned ID to assemble
the connector JSON. Only the tunnel secret goes to the connector. The
Cloudflare API token stays with the DNS provider.

The setup and system tunnel endpoints share the same service, and resolve
the provider's name to a file entry first, then a stored account. Changes
serialize with gateway and DNS changes. Creation saves the encrypted
connector before enabling the gateway. A failed save attempts to delete
the new remote tunnel. Changing mode takes the gateway writer lock, clears
convergence and wakes the gateway loop. Record reconciliation waits for
convergence. Recovery leaves a selected tunnel without credentials in
tunnel mode, so a missing secret cannot publish host ports.

At startup a configured credentials file takes precedence over stored
credentials. The file pins the connector until the operator removes that
override. `enabled = false` (`TunnelConfig::Off`) keeps a selected tunnel
selected without its connector, as lost credentials do, so the ports stay
closed. The credentials file is read at startup only when `enabled = true`. It must be
JSON with `AccountTag` and `TunnelSecret` present and `TunnelID` a UUID.
piqueld writes it, mode 0600, to `<data_dir>/ingress/tunnel/credentials.json`
beside the generated `config.json`, both mounted read-only at
`/etc/cloudflared`. While the gateway runs but `cloudflared` isn't meant
to, the credentials copy is deleted at the start of the gateway pass, even
when Docker fails. When public traffic is off, or the selected tunnel is off
or lost its credentials, the connector container goes then too, so a failing
gateway can't keep it running. When public traffic arrives on the host's
ports, the container goes once that pass has converged.
With public and private traffic both off, the pass stops the gateway and
`cloudflared` first, then deletes the copy whether or not that stop
succeeded.

`cloudflared` runs on the edge network only, with the shared hardening above.
It runs with `--post-quantum`, so it offers Cloudflare only the hybrid
post-quantum key agreement X25519MLKEM768, over QUIC and over HTTP/2, its
fallback, alike: a handshake that can't use it fails.
A credentials fingerprint is part of its spec hash, so new credentials replace
it. Changes are `ingress_start_tunnel` journal actions, and its logs are
relayed at info level. Its metrics listen on the container's loopback,
`127.0.0.1:2000`. A Docker healthcheck runs
`cloudflared tunnel --metrics 127.0.0.1:2000 ready` every 10 seconds (every 2
seconds during a 30-second start period, with a 5-second timeout and 1 retry),
and piqueld reads the outcome through the Docker API, so it needs no route to
the container.

The `tunnel` server listens for plain HTTP on `:8080`, unpublished, and serves
public routes, the webhook hostname and the probe endpoint, nothing else. The
`public` servers don't run. It has no certificate and no HTTP → HTTPS
redirect, since Cloudflare terminates TLS. It refuses every peer outside the
edge network. Only containers piqueld manages join that network: the gateway
itself, `cloudflared`, and the apps node. The host can
reach it too, as it can the private listener. `PIQUELD_INGRESS_PROXIES` is
unchanged in tunnel mode: backends still receive requests from the gateway.

While the tunnel is disconnected, ingress is unhealthy, since public routes are
unreachable. The public probe is unchanged: it reaches the probe endpoint
through Cloudflare, and the instance ID proves that the tunnel reaches this
gateway.

## Webhook, MCP and dashboard sockets

The gateway's control mount, `<data_dir>/ingress/control`, holds HAProxy's master and worker
sockets and the daemon's sockets, bound with a umask that leaves them to the
daemon's user, which the gateway runs as: the three below, and
[`traffic.sock`](#traffic-counting).

- `webhooks.sock` serves only `POST /hooks/github`, the GitHub App's
  deliveries (`api/http/webhooks.rs`), with its own router and none of the
  API's middleware. The public or tunnel listener forwards
  `https://<webhook_hostname>/hooks/github` to it, with HAProxy's
  `Content-Length` limit of 1 MiB. The daemon binds it whenever
  `ingress.webhook_hostname` is set, from the file or stored in Settings and
  applied at startup by `AddressSources::resolve`, even with ingress disabled, without
  waiting for Swarm.
- `mcp.sock` serves `ApiState::mcp_router` (`api/http/oauth/mod.rs`), whose
  only routes are `MCP_HOST_ROUTES`: the MCP endpoint, its OAuth discovery
  and the authorization server (see [agents](agents.md#discovery)), each by
  its one method. Any other path gets 404, and another method 405. Each
  route hands its request to the API router without the dashboard, trusting
  only `ingress.mcp_hostname` as `Host`, which tool calls also go through.
  The socket serves at most 32 requests at once, each within a minute, body
  included, like `webhooks.sock`'s 16 within 10 seconds (`Slots`): more get
  503, and a slower one 408. The public or tunnel listener forwards the
  routes' paths, `MCP_HOST_PATHS`, of `https://<mcp_hostname>` to it, with
  HAProxy's `Content-Length` limit at the API's own, setting `X-Forwarded-For`
  to the client address, which the socket's router trusts like the
  dashboard's. The daemon binds it whenever `ingress.mcp_hostname` is set,
  even with ingress disabled.
- `dashboard.sock` serves the same website as the daemon's TCP listeners. The
  private listener forwards every path of `ingress.private.dashboard_hostname`
  to it, setting `X-Forwarded-For` to the tailnet client. When `dashboard.sock`
  refuses connections during a daemon restart, the private server's error route
  serves a lightweight auto-refreshing `503` HTML page to requests that accept
  HTML, so page loads recover, while API calls and other requests that don't
  accept HTML keep the upstream error. The daemon's gateway
  router trusts that header on this socket only, for login throttling and the
  audit trail; a request without exactly one valid IP gets 403
  `untrusted_client`. The daemon identifies each client by asking the apps
  node's `LocalAPI` (`/localapi/v0/whois`) through its socket,
  `<data_dir>/ingress/tailscale/run/tailscaled.sock`, so it needs no
  `tailscale` CLI. The hostname is served only while the private listener is.

The webhook endpoint verifies `X-Hub-Signature-256` (`sha256=<64 hex digits>`,
HMAC-SHA256 of the body) against the application's secret with OpenSSL's
constant-time comparison (`api/service/webhooks/mod.rs`). Secrets are 32 random
bytes, hex-encoded, encrypted with the secret master key, and deleted by
lost-key recovery. Responses:

| Status | When |
| --- | --- |
| 204 | Verified. A `push` hints sync to list the repository soon, at most once per 30 seconds per repository URL; a hint inside the window is kept. Other events, or a missing `X-GitHub-Event`, change nothing. |
| 401 | Missing, malformed or wrong signature, unknown application, an ID that isn't one, or no secret. |
| 405 | Another method than `POST`. |
| 408 | The request, body included, took more than 10 seconds. |
| 413 | The body is over 1 MiB, in the daemon; HAProxy's `Content-Length` limit has the same size, untested. |
| 503 | The secret can't be decrypted, or 16 deliveries are already running. |

The endpoint never reads the payload: sync resolves branch heads with
`git ls-remote` itself, and it doesn't check that the application syncs with
`webhook`. Signature failures log a warning and 503s an error; nothing is
audited.

## Traffic counting

While the `ingress.traffic` setting is on and the gateway runs, the daemon
counts the requests each route proxies (`ingress/traffic.rs`), for the API's
`GET /api/v1/environments/{id}/traffic`, `piquelctl env traffic` and the
environment's **Traffic** tab.

- The public, tunnel and private frontends send JSON over a bounded
  1 MiB ring to `traffic.sock`. Each service backend tags the request
  with the environment, service and configured route hostname. Probes,
  redirects and daemon endpoints have no tags. The log includes the path
  without its query and only the headers used for counting. The daemon
  converts millisecond request times to microseconds. If piqueld stops,
  the gateway keeps serving and counts can be lost when the ring fills.
- The daemon binds the socket at startup, before Swarm, reads every
  connection HAProxy opens line by line, up to 1 MiB a line, and adds each
  line to an in-memory tally of hourly `traffic_hours` rows and daily
  `traffic_ranks` rows (pages, referring hostnames), flushed every minute and
  on shutdown by `Store::record_traffic`. A failed flush drops its counts
  with a warning. Rows of environments deleted meanwhile are skipped, and
  each route, day and kind keeps at most 100 distinct values.
- Visitors are hashes of the route, the client address (`client_ip`, which
  the tunnel and the apps node's PROXY header set) and the user agent, with
  a `RandomState` replaced at each UTC day, kept in memory only, up to
  200,000 a day; a visitor counts in the hour of their first page view of
  the day, so hours add up to days. A page view is a successful `GET` whose
  `Sec-Fetch-Dest` is `document`, or, without that header, answered with
  HTML, from a user agent that doesn't look like a bot.
- `retention.traffic_days` prunes both tables during reconciliation; deleting
  an environment cascades.

## Hostname reservations

Hostnames are reserved per environment in `hostname_reservations`
(`crates/piqueld-store/src/ingress/mod.rs`): the routes of its manifest rendered
for that environment, plus those its resolved spec, latest operation's target
and deployment manifest, and desired and applied gateway routes still hold. They
are recomputed in the transaction that changes their source, so they survive
pending deployments and incomplete withdrawals. Visibility doesn't affect them.
A unique violation means another environment owns the name; one of the same
application reports `hostname {hostname} is reserved by environment <name> of
this application`.

The installation reserves the effective `auth.public_url` hostname, the
dashboard hostname, the webhook hostname and the MCP hostname, with their
subdomains, in `installation_hostnames`, at every start
(`api/service/startup.rs`). Only names an environment doesn't hold already
are checked against them, and against other applications' wildcards
(`under_foreign_wildcard`). An environment that held a name before the
installation claimed it keeps saving and deploying, but `routing_table`
withholds the route, and startup logs `route hostname is reserved for the
piqueld website, its webhooks or its MCP endpoint; the gateway will not
publish it`. A `public_url` host that isn't a public DNS name, such as
`localhost`, isn't reserved. The webhook, MCP and dashboard hostnames must
all differ. The MCP hostname, and a stored webhook hostname, must also differ
from `auth.public_url`'s host (`check_mcp_hostname`,
`check_webhook_hostname`).

Startup takes the installation's hostnames over routes, but an address change
is never accepted over one. `Store::set_addresses`, which the Settings MCP and webhook
hostnames and first-run setup write through (`ApplicationService::change_hostname`), checks each hostname it adds against every
reservation in the same transaction
(`Store::claim_installation_hostnames_on`): a route that
overlaps it (`RouteHostname::overlaps`), being the name, a name below it or a
wildcard covering it, refuses the change with `HostnameConflict::Routed`,
naming the route only to a caller who can read its application. An accepted
hostname joins `installation_hostnames` at once, so no route save claims it
before the restart that serves it. Setup runs the same check through
`Store::check_addresses` before staging its rotated setup link.

A wildcard reserves its pattern. An exact name below another application's
wildcard is refused, unless that application reserved it first.

## Route status and probes

Each route's state (`Ingress::route_state`) is, in order:

1. `disabled` while public and private traffic are off, or `failed` while
   the gateway's shutdown is unconfirmed.
2. For a private route without private traffic, `disabled`, or `failed` while
   the node's removal is unconfirmed. For a public route without public
   traffic, `disabled`, or `failed` until the gateway pass that closes it
   succeeds.
3. `failed` when it needs a DNS-01 certificate that has a problem.
4. `pending` until the gateway has acknowledged it (`applied_table`, read
   once per pass). Private routes also wait for a healthy node. TCP forwards
   wait for the node to identify its tailnet and for the application network.
5. TCP-only routes report `ready` once forwarding is configured. HTTP routes
   report `ready` once their HTTPS probe passes, otherwise `pending`.

The URL's ingress check compares the HTTP listener, route name and
destination. Disabling private TCP on a preview leaves a verified HTTPS URL
ready when those fields stay the same.

While a route isn't ready, a DNS records problem replaces its message with
`DNS records (<state>): <problem>`.

Named Tailscale Services skip DNS resolution and probe the private listener
directly. Other HTTPS probes resolve the hostname first (`Ingress::resolve`).
When the route's DNS state is `managed` or `pending`,
`Dns::resolve_authoritatively` asks the
zone's authoritative nameservers over TCP, without recursion, a cache or the
hosts file. An answer the host's resolver cached before piqueld wrote the
records, such as NXDOMAIN, then can't hold a working route `pending`. In any
other state, including before a records pass has seen the route (after a
restart, or when the gateway applies a new route before a pass has run), the
host's resolver answers.
Finding the nameservers still asks the host's resolver for the zone's NS
records. Resolving and probing share a 10-second deadline.

A `ready` public route means an HTTPS request from the daemon, pinned to the
resolved addresses, validated a certificate the host trusts and reached this
gateway's probe endpoint. For a private HTTPS route to be `ready`, the apps
node must be logged in. For custom domains, the resolved addresses must
match the node's tailnet addresses exactly, or the dedicated Tailscale
Service's addresses if the domain also forwards TCP.
The private listener, reached over the edge network through a local relay sending
a PROXY header for `100.100.100.100` and the hostname as SNI, served a trusted
certificate and the endpoint. The tailnet hop itself is not probed. A wildcard
is probed on the first name in `a`–`z`, `0`–`9` below its parent that no exact
route claims (`RouteHostname::served`).

The endpoint never invokes the application: a ready route is neither a backend
health check nor proof of reachability from every network. Applications should
configure container health checks to establish backend readiness before route
cutover. Public DNS or certificate delays don't fail a deployment once its
runtime and route configuration are applied; failure to apply required gateway
configuration does, retains the required old backends, and retries. Explicit
route removals withdraw exposure as the deployment starts, before obsolete
service and network cleanup.

A route's effective visibility, the stricter of its own and its environment's
or previews' ceiling, is computed when a deployment renders the manifest, and
stored with its deployed routes. A visibility change therefore counts as a
removal and an addition (`stage_routes`): the route leaves its old listener as
the deployment starts, and joins the new one once backends are ready.

## DNS-01 certificates

Private routes and the dashboard hostname, which a public CA can't reach, and
public wildcards outside tunnel mode get certificates through ACME DNS-01
instead of HAProxy (`ingress/certificates.rs`, `crates/piqueld-config/src/dns`).
piqueld obtains them with `instant-acme`, finalizing each order with a key and
signing request from `rcgen`, and loads them into stock HAProxy; DNS credentials
stay in the daemon, so a compromised gateway can't take over a domain.

- A hostname is covered by the wildcard of its parent when the parent is
  within the zone of the provider owning it, and by its exact name otherwise.
  A wildcard route is covered by its own wildcard
  (`CertificateName::covering`).
- A hostname belongs to the provider with the longest matching zone. Two
  providers listing the same zone is a conflict
  (`crates/piqueld-config/src/dns/zones/mod.rs`).
- The ACME account lives in `<data_dir>/ingress/acme/`, one file per
  directory URL. Its settings are `ingress.acme` over the `acme_account`
  row, field by field, applied at startup without contacting the CA. The
  first order then opens the account and sets its contact. A change through
  the API opens the new account first (`Ingress::prepare_acme`), holding
  orders until it is saved and applied or dropped, so a refusal changes
  nothing.
- Issuing creates the `_acme-challenge` TXT record (TTL 60 s), publishes the
  zone, and polls each authoritative nameserver from the zone's NS records,
  over TCP without recursion or caching, every 5 seconds for up to 10 minutes,
  because OVH propagation is slow. It then answers the challenge, finalizes
  the order and deletes the record, also when issuance fails or shutdown
  interrupts the order. Each ACME step is bounded by 2 minutes. A record that
  outlives its order is deleted later:
  - The record is saved in `acme_challenges` before it is created, with the
    provider's record ID once it exists. It is forgotten once deleted.
  - Each certificate pass deletes the saved records once planning has
    refreshed the zones, in `ingress_certificate_challenge_delete` actions.
    That covers records whose deletion failed and those a crash left behind.
  - A deletion that fails is retried after about 1 minute, then after a delay
    doubling up to 1 hour. The backoff is kept in memory, so a restart retries
    at once.
  - A saved record whose zone no provider owns is kept, without an action,
    until a provider owns it again.
  - An order whose challenge name still has a saved record deletes it first,
    or fails. Too many TXT values at one name make the CA reject validation.
  - A record whose creation never returned its ID is found by its value.
  - A provider that can't or may not list records leaves such a record in
    place, and its row is forgotten. Such a provider lacks the capability or
    answers HTTP 401 or 403, as OVH does without `manage_records`. Other
    listing failures are retried.
- Files, all 0600: the account key in
  `<data_dir>/ingress/acme/account-<16 hex digits of the directory URL's SHA-256>.json`,
  and each certificate with its key in one file,
  `<data_dir>/ingress/certificates/<name>.pem` (`_wildcard.<parent>.pem` for
  wildcards), so a renewal replaces the pair atomically. The account accepts
  the CA's terms of service.
- Each pass refreshes stale zones, renews certificates with less than a third
  of their lifetime left, and retries failures with backoff from 5 minutes,
  doubling, up to 6 hours. Certificates no route needs aren't renewed, and are
  deleted once expired. A hostname no zone owns, such as while discovery fails
  after a restart, keeps a stored certificate covering it.
- Issuance, renewal and deletion are daemon-scoped journal actions with the
  `ingress_certificate_issue`, `ingress_certificate_renew` and
  `ingress_certificate_delete` phases. A failed attempt records a
  `certificate_renewal_failed` diagnostic, and the condition of the same name
  is raised while a needed certificate that failed to renew expires within 14
  days.

Zones are discovered at the first pass and hourly, which also checks
credentials. Each provider is discovered on its own schedule: one whose
discovery failed keeps its old zones and is retried after a minute, doubling
up to 15 minutes, while the others keep their hourly schedule.
`POST /api/v1/system/dns/refresh` discovers every provider at once. Provider
requests time out after 30 seconds, never follow redirects or proxies, and
fail on a response body over 4 MiB; Cloudflare lists stop with an error after
100 pages (5,000 zones) or at a page other than the one asked for. OVH stages
changes until `POST /domain/zone/<zone>/refresh`, and signs every call with
the API's clock, read from the unauthenticated `/auth/time` once an hour. OVH
lists the apex's records one type at a time (A, AAAA, CNAME, TXT), since an
empty `subDomain` filter would list the whole zone.

## Managed DNS records

`ingress/records/mod.rs` maintains each route's records through the providers
that set `manage_records`:

| Route | Records |
| --- | --- |
| private | A and AAAA to the apps node's tailnet addresses |
| public, tunnel | a proxied CNAME to `<tunnel-id>.cfargotunnel.com`; a provider that can't proxy, such as OVH, leaves the route `pending` and writes nothing |
| public, direct | A and AAAA to the public addresses, unproxied; without any, `manual` |

The webhook and MCP hostnames get a public route's records and the dashboard
hostname a private route's, though none has a status to show it. A wildcard's
records go on `*.<parent>`.

The public addresses are `ingress.public_addresses` when the configuration
file sets it, else those saved in the `public_dns` table
(`Store::set_public_addresses`), else none. `Ingress::set_public_addresses`
swaps them in place, so the next pass repoints the records without a restart.
`Ingress::preview_public_records` runs the read half of a pass for each public
hostname, ownership and `Changes::between` included, and writes nothing: the
API's `public-dns/addresses/check` returns it.

- **Ownership.** Before writing a hostname's records, piqueld creates a
  `_piqueld.<hostname>` TXT record holding the instance ID
  (`_piqueld._wildcard.<parent>` for a wildcard, since providers accept `*`
  only as a name's first label). A hostname is owned when that record is
  present and no other TXT record is at its name. An unowned hostname with A,
  AAAA or CNAME records, or another claim, is never written and reports
  `dns_conflict` with the records found, until they are removed; a foreign
  claim appearing later turns an owned name into a conflict too. After
  creating its claim, piqueld reads the name again before writing addresses:
  if another installation claimed it at the same time, it deletes its own
  claim and reports `dns_conflict`. If that deletion, or publishing it,
  fails, later passes retry it (remembered in memory, so not across a
  restart); a claim that was established before a foreign one appeared is
  kept. Other record
  types at the hostname are left alone. Claimed hostnames are kept in the
  `dns_records` table from before the first write until their records are
  deleted, so a route removed while the daemon was down is still cleaned up.
- **Lifecycle.** Records follow the routes the gateway applied
  (`applied_table`). A new route's records are written once the gateway serves
  it; a removed route's records, then its ownership record, are deleted once
  the gateway withdrew it. A visibility change therefore deletes and rewrites
  them. After a restart, every name stays `pending` until the gateway has
  converged with this daemon's configuration (`gateway_converged`), which is
  set before `cloudflared` starts, so a switch to tunnel mode repoints records
  once HAProxy runs in that mode. Turning public and private traffic off deletes
  the managed records once the gateway has stopped. A route waiting for the
  gateway, a private route while the node has no addresses, and a route while
  its kind of traffic is off keep their current records. Removing the public addresses
  or `manage_records` leaves existing records in place, with their ownership
  record and claim.
- **Reconciliation.** Every 10 seconds, the loop refreshes stale zones and
  computes the desired records from the applied routes, the mode and the
  node's addresses, without reading any. A hostname whose desired records
  changed is reconciled at once, and every hostname every 5 minutes, which
  reads its records and repairs drift, one hostname at a time. A hostname
  that failed is retried on its own after 1 minute, doubling up to 1 hour
  (kept in memory, so a restart retries at once); just before its records
  change, only that hostname is planned again.
  Same-type changes are updated in place; leftovers are deleted, then missing
  records created, so a CNAME replacing addresses, or the reverse, is written
  after the old records are gone. A failed provider call leaves the hostname
  `pending`. A route the gateway changed during the pass waits for the next.
  An unpublished OVH zone is published on the next pass even when nothing else
  changed.
- **History.** Each hostname's change is a daemon-scoped journal action with
  the `ingress_dns_create` (not owned yet), `ingress_dns_update` or
  `ingress_dns_delete` phase. Failed writes record a `dns_records_failed`
  diagnostic, which doesn't notify; failed reads are only logged. Passes that
  change nothing record no history.

## Stopped environments

The gateway serves none of a
[stopped](../../user/reference/api.md#stopped-environments) environment's
routes. It withdraws them before the stop request returns; if it can't be
reconfigured then, it tries again within ten seconds. Its URLs are `pending`
meanwhile.

The environment keeps its hostnames, its managed DNS records and its DNS-01
certificates, which are still renewed, so starting it serves its routes again
within ten seconds.

## Status and recovery

Core readiness (`ready`) describes the database, Docker and the Swarm.
Ingress has its own fields under `ingress` in `GET /api/v1/system/readiness`
(`IngressStatus` in `crates/piqueld-core/src/api/ingress.rs`):

- `healthy`: the gateway and its public listener, including the tunnel's
  connection in tunnel mode. An application network failure clears it.
- `gateway`: only whether the gateway accepted its configuration, which
  another application's broken network doesn't clear.
- `message`: which stage failed and, for an unmet host requirement (a taken
  port 80 or 443, or a Docker Engine too old), which one; other errors stay in
  the logs.
- `public`: `direct`, or `tunnel` with its `id`, `connected` and `message`.
- `private`: the apps node's `enabled`, `healthy`, `state`, `dns_name`,
  `addresses` and `message`. A broken node degrades only private routes.
  `state` is `tailscaled`'s, or `Failed` once the listener has been down for a
  minute without waiting for a person (`Node::observe` in
  `apps/piqueld/src/ingress/node.rs`). Until then the installation checks and
  the setup plan call it `pending`.
- `routes`: each route's effective `visibility`, the `dns` records its
  hostname needs, `dns_state`, `state` and `message`, only for applications the
  caller can read.

Every gateway change (network, image pull, start, replacement, recovery, route
reload, stop) is a daemon-scoped journal action with an `ingress_*` phase.
Methods decide from reads before opening an action, so steady-state passes
record no history. The gateway reads Docker through `piqueld-docker`'s
`Infrastructure` and changes it through `InfrastructureChanges`, which only an
open journal action reaches, so an unjournaled change doesn't compile. Both
send Docker's own JSON for its containers and networks to API 1.48, the
version the container spec needs, except `/version`, which an older engine
still answers. A failed request's
diagnostic names the Docker operation and HTTP status like the reconciler's. Health changes of the gateway, the apps node or the tunnel
feed the `ingress_unavailable` condition and diagnostic, which notifies under
`daemon_failures` when sustained. Each pass observes it when it ends, and
`run_availability` repeats the latest pass's result every 15 seconds: a
failing pass can wait out many 30-second Docker and HAProxy timeouts, and
observations more than 45 seconds apart would restart the failure instead of
letting it notify. Each pass acknowledges the routes it applied, but writes
only the environments whose routes changed, so a steady pass writes nothing. The
containers' logs are relayed to the daemon's after each gateway pass, normally
every 10 seconds, starting from the daemon's start, at most 100 lines per container (a warning says when a
burst had more), each cut to 4096 characters, and the relay may take at most
5 seconds of the pass. Each relay starts with the next container, so a slow
engine that uses up the time on one never starves the others. Gateway startup,
port and configuration failures leave the daemon available.

Disabling ingress and restarting removes the containers and then their edge
network, and the tunnel credentials copy, but keeps route state, HAProxy's data and configuration, and
node state on disk, and keeps accepting route-bearing manifests. Re-enabling
exposes only deployed route intent. A normal shutdown leaves the gateway serving the last applied certificates.
ACME issuance and renewal resume when piqueld restarts.

The data directory holds, below `ingress/`:

```text
data/            Previous gateway certificates, read for upgrades
config/haproxy/  active.cfg, candidate.cfg, validation.cfg, rollback.cfg and certificate bundles (0600)
control/         master.sock, worker.sock, acme.sock, webhooks.sock, mcp.sock, dashboard.sock, traffic.sock
acme/            the ACME account key
certificates/    HTTP-01, DNS-01 and Tailscale Service certificates
tailscale/       the apps node's state, socket and configuration
tunnel/          config.json, credentials.json
```

`control` and `tunnel` are regenerated; back up the rest with the database.

## Validation

`just docker-test` runs HAProxy in the isolated Docker-in-Docker harness, with
private test certificates and randomly allocated loopback host ports
(`ingress/tests/routing.rs`, `tests/replacement.rs`). It covers routing,
redirects, unknown-host rejection, network separation, gateway replacement
failure and recovery, unrelated deployments during a stalled gateway update,
withdrawals with a broken application network, a backend cutover held behind a
failing health check, forwarded client addresses arriving from the injected
ingress range, and traffic counting: its gateway logs to the daemon
throughout, and browser, bot and probe requests to a new route add up to the
expected page views, visitors, pages and referring sites.

With Pebble-issued DNS-01 certificates (`tests/dns01.rs`), it checks that a
public wildcard route serves two names below it with their own `Host`, that an
exact route below it still wins and that a name two labels deep is not
matched, that each listener serves only its own routes (a forged Host on port
80, or SNI, for a private route on the public listener gets a 404 or no
certificate), that a public → private change withdraws the route from the
public listener, that the PROXY v2 client address reaches backends in
`X-Forwarded-For`, that a container on an application's ingress network
completes TLS for a private route neither directly nor with a forged PROXY
header, and that the apps node container runs hardened and reports its state.

In tunnel mode (`tests/tunnel.rs`), with a container on the edge network
standing in for `cloudflared`, it checks that neither the gateway nor
`cloudflared` publishes a port, that the tunnel listener serves public routes
with `Cf-Connecting-IP` as the client address but not private ones, that a
container on an application's network can't reach it, and that returning to
direct mode removes `cloudflared` and its credentials. Distinct backend
responses establish that requests actually switch destinations.

Persistent HTTP/1, HTTP/2, WebSocket and SSE connections are exercised across
reloads (`tests/traffic.rs`). The HTTP-01 scenario uses Pebble to validate a
public hostname through the gateway. It advances the renewal clock and checks
that a gateway restart serves the renewed certificate without another daemon
pass. DNS record
reconciliation runs against an in-memory provider (`records/tests.rs`), and
the Cloudflare and OVH clients against recorded responses.

### Before a production rollout

Public CA validation needs a real domain and reachable ports, which the
isolated suite can't establish. Deploy a disposable application on a domain
whose A/AAAA records point at the installation. From a separate internet
connection, verify the HTTP redirect and the trusted HTTPS response, inspect
the issuer and expiry, and confirm that `/.well-known/piqueld-ingress` returns
this installation's ID. Check both IPv4 and IPv6 when publishing both records,
and keep certificate issuance and renewal diagnostics under observation.

The apps node needs a real tailnet, so CI doesn't run it. Before relying on
private routes, enable `[ingress.private]`, deploy a disposable private route,
and point its A/AAAA records at the node's addresses. From a tailnet device,
the route must answer over trusted HTTPS, `http://` must redirect, and the
backend must see the device's tailnet address in `X-Forwarded-For`. From a
device off the tailnet, connecting must fail. On the server's public address,
plain HTTP for the hostname must answer 404, and HTTPS must fail during the
TLS handshake, unless a public wildcard covers the hostname: then TLS succeeds
with the wildcard's certificate and the request gets 404. The same
applies to the dashboard hostname: from a tailnet device, the website must
load over trusted HTTPS, passkey login must work, and the audit trail must name
the device's tailnet user.

A real tunnel needs Cloudflare, so CI doesn't run one either. Before relying on
it, enable `[ingress.tunnel]`, deploy a disposable public route, and create its
proxied CNAME. From the internet, the route must answer over HTTPS with the
backend seeing the client's address in `X-Forwarded-For`, and status must show
the tunnel connected. From outside, a port scan of the server must find ports
80 and 443 closed.

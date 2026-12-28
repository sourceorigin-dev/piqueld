# Ingress

Trace a [route](../../user/networking/routes.md) from the environment that
owns its hostname to the listener that answered. A working gateway can
serve the wrong set of names. A working route can lead to a failing service.

## Follow a hostname

1. Find the environment's reservation in `crates/piqueld-store/src/ingress`.
   Check the rendered visibility. An environment or preview can restrict
   what its manifest exposes.
2. Compare the desired routing table with the one Caddy accepted. Start
   at `Ingress::apply` in `apps/piqueld/src/ingress`. The paths below
   are relative to that directory.
3. Check the [probe](#route-status-and-probes) for that name, then test
   the service separately. For client-side checks, see the
   [networking guide](../../user/networking/routes.md).

## Hostname reservations

Two environments can't share a name by choosing different listeners.
The transaction that changes a source of hostnames also updates its
reservations. A name can still belong to an earlier deployment or an
applied route after it disappears from the saved manifest. Releasing it
at save time would let a second application claim traffic the first one
still serves.

An installation hostname can also displace an existing route. The
environment keeps its reservation, but the routing table withholds
the route. Check the daemon's startup log before changing the manifest.

## Components

A deployment and the background gateway loop can both change routes.
They share a writer lock. A change to one application's routes produces
a configuration for the whole installation. See how
[rollout and withdrawal](docker-reconciliation.md#ingress-coordination)
fit around that write.

### Listeners

Start in `configuration.rs`. Follow both TLS hostname selection and HTTP
routing. An exact private name must stay out of a public wildcard even
when private ingress is off. The public wildcard can complete the TLS
handshake for that name, but the request must still get a 404.

Routed containers can reach the gateway over an overlay. The tunnel
listener rejects peers outside the edge network. The private listener
restricts clients to tailnet ranges. For a failed handshake check the
client supports TLS 1.3 with `x25519mlkem768`.

### Networks

The gateway joins an ingress overlay for each environment it proxies.
Redirects alone need no overlay. The edge bridge gives the gateway
outbound access and connects it to the apps node and tunnel connector.
Those two peers stay off the application overlays.

### Client addresses

Check which peer supplied the address. Caddy replaces client-supplied
forwarding headers on direct public requests. The private listener takes
the address from the apps node's PROXY header. The tunnel listener uses
`Cf-Connecting-IP`. Both trust those inputs only from the edge network.

A service trusting `PIQUELD_INGRESS_PROXIES` trusts the other routed
services on its overlay too. That distinction matters when using an
address for access control.

### The apps tailnet node

Trace a private request through `node.rs` to the private listener.
The apps node and the daemon's own tailnet node have separate identities.
Check the apps node's addresses when a private hostname points to a
healthy daemon but the application is unreachable.

For a Tailscale Service under `.ts.net`, start in `tailnet_services.rs`.
MagicDNS supplies the name and the apps node supplies the certificate
through its local API. The DNS-01 path below applies to custom domains.

### Cloudflare Tunnel

In tunnel mode `cloudflared` forwards public traffic to one internal
listener. Caddy still selects the route. A hostname change therefore
belongs in the routing table. The connector needs its tunnel secret,
while the provider retains the Cloudflare API token. Losing the secret
or disabling the selected connector stops it without opening host ports
80 and 443. Only an explicit mode switch does that. See `tunnel.rs`.

### Webhook, MCP and dashboard sockets

Check both the gateway configuration and the daemon router behind the
socket. The public webhook and [MCP](agents.md#discovery) hostnames
expose selected endpoints. The dashboard uses the private listener.
Forwarding the general dashboard router on a public socket would
expose paths the gateway was never meant to serve.

### Traffic counting

Follow `traffic.rs` if access counts go missing. Caddy writes access
logs synchronously. A reader that stops draining the socket can delay
requests once the buffer fills. Test stalled consumers as well as a
missing socket.

## Configuration changes and replacement

A normal reload changes routes through the admin socket. A container
replacement needs the old listener's ports. The gateway saves recovery
state before stopping the old container so the next pass can finish
or undo an interrupted switch.

A missing application network normally leaves its accepted destinations
in place while other applications update. Explicit withdrawals still
proceed. A normal gateway upgrade waits for the network to be repaired.
An overlay overlapping the tailnet ranges while private ingress is on
must instead be detached and its routes withdrawn. Otherwise a routed
container could appear to be a tailnet peer.

A switch between tunnel and direct mode can't keep the old
listeners. It withdraws the affected application's routes rather than
attaching an unverified network.

## Route status and probes

The probe reaches a gateway endpoint with a trusted certificate. It never
calls the backend. Private probes reach the listener locally.
For a custom domain the probe also checks DNS against the apps node's
addresses. Tailscale Service probes skip DNS. Test the tailnet hop
from a separate device.

DNS propagation and certificate issuance can outlast a successful
deployment. Failure to apply required gateway configuration blocks
the rollout itself.

### DNS-01 certificates

The daemon runs DNS-01 and gives Caddy the resulting certificates.
The gateway never needs the DNS credentials. Follow `certificates.rs`
and `crates/piqueld-config/src/dns` for provider selection. The most
specific zone wins. Two providers claiming the same zone conflict.

A challenge can outlive a failed order. Preserve the cleanup record
across interruption and allow time for every authoritative nameserver
to see the TXT record.

### Managed DNS records

Certificate validation and [address management](../../user/networking/dns-records.md)
have different lifetimes. In `records/mod.rs`, follow the applied table
through the ownership check. A claim must be read back after creation
because two installations can race. Withdrawing a route removes its
managed addresses before releasing the claim. Turning off record
management leaves existing records in place.

### Stopped environments

Stopping withdraws traffic but keeps the hostname, managed records and
certificate renewal. Treating a stop as a deletion would give another
environment a chance to take the name.

## Status and recovery

Separate a failed gateway pass from a failing hostname. Check the
application and network in the daemon log, then compare the accepted
routes with the desired ones. After a restart, record reconciliation
waits for the gateway to converge before changing DNS.

## Validation

Run `just docker-test` from the checkout root. The isolated suite uses
real gateway containers and local certificate authorities. Check both
sides of a listener change with distinct backend responses. Exercise
an existing connection across reload and a fresh handshake after renewal.

### Before a production rollout

The isolated suite can't establish public DNS propagation, real tailnet
access or Cloudflare connectivity. On an authorized test installation,
check each published address family from a separate network. Verify
the certificate and the backend's view of the client. For private
routes, check both on and off the tailnet, including a name under a
public wildcard. In tunnel mode confirm that the gateway publishes no
host ports.

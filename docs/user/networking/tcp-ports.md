# Publishing TCP ports

Publish a TCP port of a service on the host, so that clients on the internet
reach it with their own protocol, such as a mail server answering SMTP on port
25. For private TCP access over the tailnet, you can instead add ports to a
[Tailscale Service](private-routes.md) without publishing them on the host.

HAProxy forwards TCP connections to the service. The application handles
TLS, including STARTTLS and implicit TLS such as SMTPS on 465 or IMAPS on
993. By default the application sees the gateway address. If you need the
client address for SPF checks, rate limits or logs, configure the backend
and gateway for [PROXY v2](#preserve-ipv4-and-ipv6-with-proxy-v2).

Publishing a port takes two steps.

1. Whoever writes the application declares the ports its services publish.
2. An account with the `ports:publish` permission grants those ports to an
   environment, such as `production`. Only then does piqueld publish them.

Previews are never granted ports, so a preview of a branch never takes over
production's mail port.

## Before you start

- You need `apps:write` on the application to declare ports, and
  `ports:publish` to grant them. No preset includes `ports:publish`; `admin` on
  every application holds it, and it can be granted on its own (see
  [permissions](../accounts/permissions.md#host-ports)).
- Enable [public ingress on the host](routes.md). With public traffic off
  or using a tunnel, grants remain saved and the gateway keeps the TCP
  ports closed. Switching back to host ports activates eligible grants.
- Choose host ports nothing else on the host uses. piqueld reserves 80 and 443
  for its [gateway](routes.md), and 2377 and 7946 for Docker Swarm.
- Open the ports in every firewall in front of the host; see
  [Firewalls](#firewalls).

## Declare the ports a service publishes

Each port forwards a host port to a container port, the same one unless you
say otherwise. Deploy the declaration to the environment. The service can
run multiple replicas and keeps its usual rollout order.

### In the dashboard

On the service's **Security** tab, select **Show** beside **Host ports**. Add
each **Host port** and, if it differs, its **Container port**, then select
**Save changes**.

### With piquelctl

```console
piquelctl app service ports mail stalwart 25 465 587 993 --deploy
```

Each value is `PUBLISHED[:TARGET]`: `2525:25` forwards host port 2525 to
container port 25. `--deploy` also deploys the change; without it, the
command only saves it. Running the command again replaces the list, and running it
without ports removes them all.

### In the manifest

```toml
[[spec.services]]
name = "stalwart"
ports = [
  { published = 25 },
  { published = 465 },
  { published = 587 },
  { published = 993 },
]

[spec.services.source]
type = "image"
image = "stalwartlabs/stalwart:v0.13"
```

Add `target = 2525` to forward to another container port. A
[variable](../reference/manifest.md#variables) gives each environment its own
host port, such as `published = "${{ vars.smtp_port }}"`, so staging can
publish 2525 while production publishes 25.

The [manifest reference](../reference/manifest-settings.md) lists the rules:
at most 16 ports a service, each host port once in the application, each
container port reached by one host port.

Until an environment is granted a port, its service runs without publishing
it, and `piquelctl app plan` and each deployment warn with
`port_not_granted`.

## Grant ports to an environment

Granting a port lets anyone who can deploy the application expose whatever it
runs on that port to the internet, on every address of the host.

### In the dashboard

On the environment's **Settings** tab, the **Host ports** card lists the ports
the environment holds and the ports its services declare.

1. Enter the port in **Port to grant** and select **Grant port**.
2. Confirm that the port will be reachable from the internet.

Select **Revoke** beside a port to withdraw it.

After each change, the card loads the environment's ports again before it
accepts another one.

### With piquelctl

```console
piquelctl env ports mail production 25 465 587 993
```

The list replaces the environment's ports. Run it without ports to revoke them
all:

```console
piquelctl env ports mail production
```

A grant change refreshes HAProxy without restarting the application.
Adding or removing a listener replaces the gateway container and briefly
interrupts connections on other routes. Backend changes on an existing
listener use a gateway reload.

A port belongs to one environment at a time. Granting one another environment
holds fails with `port_taken`, and granting 80, 443, 2377 or 7946 with
`port_reserved`. Revoke the port from the other environment first.

## Check that it works

`piquelctl env show mail production` lists each port and what it does:

```text
Port: 25 to stalwart:25: serving
Port: 465 to stalwart:465: not granted; `env ports` grants it
```

| State | Meaning |
| --- | --- |
| `serving` | HAProxy has the mapping and the service has a healthy replica |
| `down` | The gateway or service is unavailable |
| `pending` | The mapping is waiting for the gateway. See [Troubleshooting](#troubleshooting) |
| `not_granted` | A service declares it, but the environment isn't granted it |
| `unused` | Granted, but no deployed service declares it |

The dashboard shows the same states on the **Host ports** card. If the
gateway fails to apply a change, piqueld keeps showing the last mapping
it applied until it replaces or removes that mapping or the daemon
restarts. A port marked `down` after a failed revocation may still accept
connections. Check from another host before assuming access has stopped.

A healthy replica alone doesn't prove the application is listening on
the right port. Test from outside the host's network. For SMTP, try both
address families if you serve both.

```console
nc -4 -v mail.example.com 25
nc -6 -v mail.example.com 25
```

Check for a greeting such as `220 mail.example.com ESMTP`. With PROXY v2,
also compare the application's log with the client's public IP address.

## How clients reach the service

HAProxy listens on the host port and connects to the service over the
environment's ingress network. A hostname is optional. The gateway forwards
the byte stream unchanged unless you enable PROXY v2. Leave PROXY protocol
off at both ends for a service that expects ordinary TCP.

### Preserve IPv4 and IPv6 with PROXY v2

When the backend understands PROXY v2, you can have HAProxy send the address
and source port it saw before forwarding any application data. Set this on
the service and grant the host port as usual.

```toml
ports = [{ published = 25, target = 2525, proxy_protocol = true }]
```

With `piquelctl`, use `25:2525+proxy` for the port. In the dashboard enter
`25` for **Host port** and `2525+proxy` for **Container port**. The Ports
page identifies these mappings as **PROXY v2**.

- Configure the backend to expect a binary PROXY header before any TLS
  handshake or greeting. Trust only the gateway. Other containers able to
  reach the backend directly could otherwise supply their own headers.
- Use a dual-stack gateway network. A forwarding proxy or upstream NAT can
  hide the original address. Check the backend logs from external IPv4
  and IPv6 clients before publishing an AAAA record.

## Firewalls

Docker publishes the gateway's ports on every host address. Forwarded
connections can bypass host input rules. Filter access for both IPv4 and
IPv6 at your provider's firewall or in the host's forwarding rules.
Omitting an `AAAA` record still lets clients connect to an IPv6 address
directly.

The gateway also listens on its attached ingress networks. Services on
those networks can connect directly to the gateway without going through
your provider's firewall. Enforce any client restrictions at the service
too.

## DNS and your provider

- Point the name clients use at the host's public IPv4 address with an
  `A` record. Add an `AAAA` record after testing IPv6. For mail, add an
  `MX` record naming that host. In Cloudflare, leave the record **DNS only**.
- Many providers block port 25, often outbound and sometimes inbound, until
  you ask them to lift it. A mail server that sends mail also needs a reverse
  DNS (PTR) record for the host's address, which your provider sets.
- A host behind NAT, such as a home router, needs the port forwarded to it.

## Troubleshooting

**A port stays `pending`.** Check that public ingress uses host ports and
the environment is running. Look at gateway health and daemon logs. If a
program already holds a port, free it or choose another port. If the gateway
cannot verify an existing route's network, it waits to add new host ports
until the network is repaired or the route is withdrawn. Revoking a port
still closes its listener, though Docker can hold the binding until then.
The gateway retries automatically.

**Clients time out.** Check [firewalls](#firewalls) and
[provider restrictions](#dns-and-your-provider). Verify that the application
listens on the configured container port and expects the selected protocol.

**The application logs a gateway address.** This is expected for ordinary
TCP. If you enabled [PROXY v2](#preserve-ipv4-and-ipv6-with-proxy-v2),
check the backend's trusted proxies and test from outside the host.
An upstream proxy or address translation can hide the original address.

## Inventory the host

Run `piquelctl ports` with `system:read` to see reserved ports and local TCP
listeners by address family. The same report at `GET /api/v1/ports` includes
grants and service bindings for applications you can read. A reservation
prevents an application from taking a port even when nothing listens on it.

The socket tables describe the daemon's network namespace. A loopback
listener accepts local traffic, and a wildcard listener binds every address
in its family. Docker can forward a port without a listening socket. Check
the service bindings too, and test from outside to verify firewall access.

In the dashboard, open **Settings → Ports**. Under **Host port grants**,
select an environment to manage its grants, including its first grant.
**Private TCP routes** lists ports forwarded through Tailscale Services.
**TCP listeners** shows listening addresses and keeps the gateway and
Swarm ports visible even without a listener. The page refreshes every 30
seconds or when you select **Refresh ports**.

![Host port grants and reserved TCP listeners in Settings](../../images/networking/host-ports.png)

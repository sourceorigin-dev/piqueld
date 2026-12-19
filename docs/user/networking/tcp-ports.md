# Publishing TCP ports

Publish a TCP port of a service on the host, so that clients on the internet
reach it with their own protocol, such as a mail server answering SMTP on port
25. Use it for what [routes](routes.md) can't carry: routes serve HTTP and
HTTPS only.

A published port carries the connection unchanged. piqueld doesn't terminate
TLS on it, so STARTTLS and implicit TLS (such as SMTPS on 465 or IMAPS on 993)
work as the application sets them up, with its own certificates. The
application sees each IPv4 client's real address, which a mail server needs
for SPF checks, rate limits and logs; see
[How clients reach the service](#how-clients-reach-the-service) for IPv6.

Publishing a port takes two steps, by different people:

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
- Choose host ports nothing else on the host uses. piqueld reserves 80 and 443
  for its [gateway](routes.md), and 2377 and 7946 for Docker Swarm.
- Open the ports in every firewall in front of the host; see
  [Firewalls](#firewalls).

## Declare the ports a service publishes

Each port forwards a host port to a container port, the same one unless you
say otherwise. A service publishing ports runs one replica and rolls out
stop-first: only one container can hold a host port, so each deployment has a
few seconds without it. A declaration takes effect with the environment's
next deployment.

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
container port reached by one host port, one replica, and no `start-first`
rollout.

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

Within a few seconds, piqueld publishes each granted port its services
declare, and withdraws each revoked one. That restarts the services
involved; nothing else is deployed. One exception: when the latest deployment
failed with `port_in_use`, revoking the port it needed lets piqueld retry
that deployment, jobs included.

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
| `serving` | Docker publishes it to a running, healthy container |
| `down` | Published, but no container is running and healthy; see the service's logs |
| `pending` | Granted, not published yet: wait for the next scan, or see [Troubleshooting](#troubleshooting) |
| `not_granted` | A service declares it, but the environment isn't granted it |
| `unused` | Granted, but no deployed service declares it |

A port Docker still publishes shows as `serving` or `down` until Docker stops
publishing it, such as in the seconds after you revoke it. While an update
moves a service to another port, the states can lag for the seconds its old
container takes to stop. The dashboard shows
the same states on the **Host ports** card.

Then connect from a machine outside the host's network, such as a phone on
mobile data, and check the address the application logs:

```console
nc -v mail.example.com 25
```

A mail server answers with its greeting, such as `220 mail.example.com ESMTP`,
and logs your public address. A connection made from the host itself can be
logged with a Docker gateway address instead, so test from outside.

## How clients reach the service

piqueld publishes each granted port in Docker's host mode. Docker forwards the
host port straight to the container, keeping the client's address. Clients
can't claim another address: there is no proxy in between, and no PROXY
protocol header to trust.

This holds over IPv4. Services get no IPv6 address, so Docker relays a client
connecting over IPv6 through its own proxy, and the service sees a Docker
gateway address instead of the client's. A service that needs every client's
address, such as a mail server, should be reached over IPv4 only: publish an
`A` record for its name, not an `AAAA` record.

Leave the PROXY protocol off in the application: in Stalwart, list no proxy
trusted networks. If you put a load balancer in front of the host that
sends PROXY protocol headers, trust only that balancer's addresses, so a
client connecting directly can't send its own header.

## Firewalls

Docker sets up its own forwarding rules for published ports, which bypass
`ufw`, `firewalld` and the NixOS firewall's input rules on the host. To limit
who may connect, add rules to the `DOCKER-USER` chain, or filter in your
provider's network firewall. Opening a port in the host's firewall is not
enough when your provider filters traffic too: allow it in the provider's
security group or firewall as well.

`DOCKER-USER` filters only the IPv4 connections Docker forwards. Docker's proxy
on the host accepts IPv6 connections instead, and leaving out an `AAAA`
record doesn't stop a client connecting to the host's IPv6 address directly.
To refuse IPv6 clients, or to limit who connects over IPv6, block or filter
the port for IPv6 in the host's firewall or your provider's.

## DNS and your provider

- Point the name clients use straight at the host's public IPv4 address with
  an `A` record, and for mail an `MX` record naming it. Leave out an `AAAA`
  record, as [How clients reach the service](#how-clients-reach-the-service)
  explains. In
  Cloudflare, leave the record **DNS only**: its proxy carries HTTP, not SMTP or
  IMAP.
- That record reveals the host's address, even when your web traffic arrives
  through a [Cloudflare Tunnel](cloudflare.md) that otherwise keeps it hidden.
  A Tunnel can't carry these ports for ordinary clients, who don't run
  `cloudflared`. Cloudflare Spectrum can proxy TCP, but needs a paid plan and
  has its own limits for private origins.
- Many providers block port 25, often outbound and sometimes inbound, until
  you ask them to lift it. A mail server that sends mail also needs a reverse
  DNS (PTR) record for the host's address, which your provider sets.
- A host behind NAT, such as a home router, needs the port forwarded to it.

## Troubleshooting

**The deployment fails with `port_in_use`.** Another program, container or
service on the host already listens on the port. piqueld checks before it
changes the service, so the service keeps the ports it had, unless a job of
that deployment already stopped it, such as a migration with `stop_service`:
then it stays stopped until the deployment goes through. Stop the other
listener, or publish another port. An environment with automatic rollback
returns to its previous deployment: deploy again once the port is free.
Otherwise piqueld retries on its next full scan, so the port opens once it is
free; a stopped environment retries only once you start it.

**A deployment that moves a port to another service times out.** Before a
[job](../reference/manifest.md#jobs) runs, piqueld starts the services it
depends on while the rest of the environment keeps running. If one of them
takes a port another service gives up in the same deployment, it waits for
the port until the deployment times out. Move the port in two deployments:
remove it from the service that has it, then add it to the other.

**A port stays `pending`.** Check the environment's latest operation, with
`piquelctl env show` or on its page: a `port_in_use` failure names what holds
the port.

**Clients time out.** Check every firewall between them and the host:
[Firewalls](#firewalls) and [DNS and your provider](#dns-and-your-provider).

**The application logs a Docker address, not the client's.** The connection
came over IPv6, from the host itself, or through a proxy you added. Remove the
name's `AAAA` record, test from outside over IPv4, and see
[How clients reach the service](#how-clients-reach-the-service).

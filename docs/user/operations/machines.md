# Adding machines

A machine is another computer joined to the host's Docker Swarm, such as a
larger machine on your tailnet. The host stays the Swarm's only manager and
keeps running the daemon. Each machine has a priority, a state, a capacity for
previews, and whether it alerts when it's unavailable. The host is a machine
too, always present.

piqueld doesn't place previews on other machines yet: every preview still
runs on the host, and an unavailable machine doesn't alert yet. Adding
machines now joins them to the Swarm and saves the settings placement and
alerts will use. The dashboard already shows a machine that's down as **Off**
when its alert is off.

This page adds a machine named `nixosbtw` to the Swarm of a host whose
tailnet address is `100.64.0.1`. The machine's tailnet address is
`100.64.0.2`.

## Before you start

- A second Linux machine with Docker Engine, and a network between it and
  the host that encrypts its traffic, such as a
  [tailnet](https://tailscale.com). Its access rules should let only the
  host reach the machine's Docker Engine, and only the two machines reach
  each other's Swarm ports: 2377/tcp on the host, and 7946/tcp, 7946/udp and
  4789/udp on both.
- Root on both machines.
- Adding, changing and removing machines needs `settings:manage`; seeing them
  needs `system:read` or `settings:manage`. See
  [permissions](../accounts/permissions.md#grants).
- Anyone who controls the host controls every machine: the Swarm's manager
  can run any container on them, and the daemon reaches their Docker Engine
  without credentials.

## Put the Swarm on the tailnet

Machines reach the Swarm at the address its manager advertises. piqueld
creates the Swarm on 127.0.0.1 unless
[`docker.swarm_address`](../reference/configuration-settings.md#dockerswarm_address)
names another address, and Swarm can't move a manager to another address
later.

1. On the host, set `docker.swarm_address` to the host's tailnet address in
   `/etc/piqueld/config.toml`, then restart piqueld:

   ```toml
   [docker]
   swarm_address = "100.64.0.1"
   ```

   With the [NixOS module](../reference/nixos.md#machines), set
   `services.piqueld.settings.docker.swarm_address`. The module then opens
   the Swarm's ports on `tailscale0`.

2. If piqueld already ran on the host, its Swarm is on 127.0.0.1: re-create
   it on the new address.

   **This stops every application for a few minutes.** It deletes every
   service, network, secret and config of the Swarm. Your volumes and images
   stay, and piqueld keeps its own copy of everything it deployed, secret
   values included.

   ```console
   sudo systemctl stop piqueld
   sudo -u piqueld piqueld --config /etc/piqueld/config.toml swarm recreate --yes
   sudo systemctl start piqueld
   ```

   On NixOS, pass the generated configuration instead: the `--config` file in
   `systemctl cat piqueld`. Once it starts, piqueld deploys every environment
   and preview again, from what it last deployed.

## Set up the machine

The machine's Docker Engine answers on the tailnet, and the machine joins the
Swarm.

### With the NixOS module

Import `inputs.piqueld.nixosModules.piqueld-machine` in the machine's
configuration:

```nix
{
  imports = [ inputs.piqueld.nixosModules.piqueld-machine ];
  services.tailscale.enable = true;
  services.piqueld-machine = {
    enable = true;
    manager = "100.64.0.1";
    address = "100.64.0.2";
    joinTokenFile = "/run/agenix/piqueld-machine-token";
  };
}
```

`joinTokenFile` holds the Swarm's join token for workers. Print it on the
host, and save it as a secret on the machine, such as with agenix:

```console
sudo docker swarm join-token --quiet worker
```

The module serves the Docker Engine on port 2375 of the machine's tailnet
name, opens the Swarm's ports on `tailscale0`, and joins the Swarm once. The
[NixOS module reference](../reference/nixos.md#machines) lists its options.

### By hand

1. Make the machine's Docker Engine listen on port 2375 too, in
   `/etc/docker/daemon.json`, then restart Docker:

   ```json
   {
     "hosts": ["unix:///var/run/docker.sock", "tcp://100.64.0.2:2375"],
     "tls": false
   }
   ```

   Open port 2375 to the host only.

2. Print the token on the host:

   ```console
   sudo docker swarm join-token --quiet worker
   ```

3. Join the Swarm from the machine, with its tailnet address:

   ```console
   sudo docker swarm join --token <token> --advertise-addr 100.64.0.2 --data-path-addr 100.64.0.2 100.64.0.1:2377
   ```

## Add the machine

piqueld only accepts nodes that are machines. While another machine is in
the Swarm without being one, deployments fail with
`swarm_topology_unsupported`.

In the dashboard:

1. Open **Machines**, in the **System** section, and select **Add machine**.
2. Fill in **Name** with `nixosbtw` and **Docker Engine** with
   `tcp://100.64.0.2:2375`, or the machine's tailnet name when the NixOS
   module serves it.
3. Choose whether it **Runs previews**, and how much they may reserve on it:
   leave a field empty for no limit.
4. Set its **Priority**, and turn **Alert when unavailable** off for a
   machine that's often off, such as a workstation.
5. Select **Save machine**.

With `piquelctl`:

```console
piquelctl machine set nixosbtw --docker tcp://100.64.0.2:2375 --previews --max-previews 5 --priority 10 --alert false
```

In the [configuration file](../reference/configuration.md#machines), or with
the [NixOS module](../reference/nixos.md#machines)'s
`services.piqueld.settings.machines`:

```toml
[machines.nixosbtw]
docker = "tcp://100.64.0.2:2375"
priority = 10
alert = false

[machines.nixosbtw.previews]
previews = 5
```

A machine the file declares is read-only in the dashboard and `piquelctl`.

Before its next change, piqueld asks each machine's Docker Engine for its
Swarm node, and labels that node with the machine's name. It then knows the
machine by name, even while it's off. A machine that hasn't joined yet shows
how to join it on the **Machines** page and in `piquelctl machine show`.

Machines are part of the installation, not of an application, so the
manifest can't set them.

## Check that it works

The **Machines** page lists every machine with its state, priority, what
Swarm reports, its room for previews, and whether it alerts. With
`piquelctl`:

```console
$ piquelctl machine list
NAME      STATE   PRIORITY  SWARM  PREVIEWS                                 ALERT  SOURCE
host      active  0         ready  any millicores, any bytes, any previews  off    default
nixosbtw  active  10        ready  any millicores, any bytes, 5 previews    off    changed
```

A machine is `down` while Swarm doesn't hear from it, such as while it's
off. What runs on the host carries on.

## Change or remove a machine

Change any setting with **Edit** on its row, or `piquelctl machine set` with
only the options to change:

```console
piquelctl machine set nixosbtw --state draining
```

A draining machine gets nothing new. A disabled one gets nothing new either,
and doesn't alert.

To remove one:

1. Note its node ID, from `piquelctl machine show nixosbtw`.
2. On the machine, leave the Swarm:

   ```console
   sudo docker swarm leave
   ```

3. On the host, remove its node, with the ID from step 1. Swarm takes a
   few seconds to notice the machine left, so `--force` removes it at once:

   ```console
   sudo docker node rm --force <node ID>
   ```

4. Select **Remove** on its row, or run `piquelctl machine remove nixosbtw`.
   For a machine the configuration file declares, remove its table from the
   file instead, and restart piqueld.

Until step 4, its node is gone and the machine shows as `not joined`. The
host is always a machine: **Reset** on its row, or `piquelctl machine remove
host`, puts its settings back to their defaults.

## Troubleshooting

- **Deployments fail with `swarm_topology_unsupported`.** The Swarm has a
  node that is no machine: another manager, a worker no machine names, or
  one whose Docker Engine didn't answer when it joined. The daemon's log
  (`journalctl -u piqueld`) names the node. Add the machine, make its engine
  reachable, or remove the node with `docker node rm`.
- **The Machines page says the Swarm advertises another address.** Machines
  can't stay joined there: [re-create the Swarm](#put-the-swarm-on-the-tailnet).
- **A machine is `not joined`, with its engine unreachable.** piqueld can't
  reach its Docker Engine to match it. Check its **Docker Engine** address,
  the machine's firewall, and the tailnet's access rules.
- **piqueld waits for Swarm, and `docker info` says the manager failed to
  listen on its address.** The host lost the address the Swarm was created
  on. Set `docker.swarm_address` to one it keeps, such as its tailnet
  address, then [re-create the Swarm](#put-the-swarm-on-the-tailnet).
- **A machine stays `down` after it restarts.** It can't reach the host's
  port 2377. Check the host's firewall and the tailnet's access rules.
- **Saving fails with `machine_invalid`.** A machine other than the host
  needs its **Docker Engine**, and the host takes none.
- **Saving fails with `integration_pinned`.** The configuration file
  declares the machine. Change it there.

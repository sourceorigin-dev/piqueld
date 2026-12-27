# Updating piqueld

piqueld checks for newer versions of itself and tells you when one is out. It
never updates itself: you choose when to install the update.

## Before you start

Reading the update status needs `system:read`, checking now and installing
an update or going back need `system:operate`, and choosing a channel needs
`settings:manage`; see
[permissions](../accounts/permissions.md). Both the dashboard and
`piquelctl` need `system:read` to follow an update. If the dashboard
can't read progress, the update can still finish. Ask someone with
`system:read` to check the result before you reload.

## Choose a channel

An installation follows one of two release channels:

- **Stable**: the versions the maintainers release. It is the default.
- **Nightly**: the latest `main`, built every night once its checks pass, and
  from each release. Nightlies get fixes and features first, and their
  breaking changes too.

A new installation follows the channel its build was published on, or
stable. The channel is the [daemon setting](settings.md)
[`updates.channel`](../reference/daemon-settings.md). On the dashboard, open
**Daemon status**, select **Updates** and choose a **Channel**. You can also
change it on **Settings**. With `piquelctl`:

```console
piquelctl settings set updates.channel nightly
```

While `updates.check` is on, piqueld checks the new channel at once. Moving
from nightly to stable keeps the nightly you run until stable has a newer
build: piqueld can't go back to an older version, as each version may update
its database.

To pin the channel in the daemon's configuration file instead, set it under
[`[settings.updates]`](settings.md):

```toml
[settings.updates]
channel = "nightly"
```

On NixOS without [managed updates](../reference/nixos.md#update-without-rebuilding),
the flake decides which builds the host gets: follow the channel's tag with the
piqueld input, and pin the same channel in the module:

```nix
{
  inputs.piqueld.url = "github:sourceorigin-dev/piqueld/nightly";
  # In your NixOS configuration:
  services.piqueld.daemonSettings.updates.channel = "nightly";
}
```

With managed updates, the channel alone decides which builds piqueld
installs: pin it with `daemonSettings` as above.

## See whether an update is out

piqueld checks its channel every hour, or as often as the daemon setting
[`updates.check_interval_minutes`](../reference/daemon-settings.md) says: on
**Settings**, or with `piquelctl settings set updates.check_interval_minutes
360` for every six hours. When a newer build is out, the dashboard's sidebar
shows **Update available** and its version, and destinations receiving the
**Updates** [notification category](notifications.md) get one notification
for it, and a reminder if it is still the newest once piqueld's
[history](history.md) no longer holds the first.

1. Select **Check for updates** at the foot of the sidebar, which reads
   **Update available** while a newer build is out, or **Updates** on
   **Daemon status**.
2. Select **Check now**. Compare **Running** with **Newest build**.
3. Read **What’s changed** to see the changes in every newer build on your
   channel, newest first. Each summary keeps the release’s highlights,
   upgrade instructions and feature groups. Select **Full changelog** under
   a summary to list every pull request in that build. Releases without a
   summary show that list directly. Select **What’s changed** to collapse
   the list.
   **Release notes** opens the newest build’s release page.

![The Updates dialog shows piqueld 0.2.0 running and the changes in 0.3.0 and 0.2.1](../../images/operations/updates.png)

To check from your machine, run `piquelctl`:

```console
piquelctl update check
```

```text
piqueld 0.2.0 follows the stable channel
Update available: 0.3.0
Release notes: https://github.com/sourceorigin-dev/piqueld/releases/tag/v0.3.0
0.3.0
  Highlights
  - Slack alerts: Send deployment alerts to Slack.
  Backups
  - Restore a backup from the Updates dialog.
  Other fixes and performance improvements · 1
  Full changelog
  - feat(ui): send deployment alerts to Slack (#1042)
  - feat(ui): restore a backup from the Updates dialog (#1051)
  - fix(server): retry a failed backup upload (#1057)
0.2.1
  - Retry failed update checks sooner.
To update: Install it with piquelctl update apply or the dashboard, or on the host: sudo piqueld update
Last checked: 2026-11-25 09:12:44Z
Checks: every hour
```

`piquelctl update status` shows the same without checking. Through the API,
they are [`GET /api/v1/system/updates`](../reference/api.md) and `POST
/api/v1/system/updates/check`. Both return the changes in `release_notes`
when available.

## Install the update

Read the release notes first: before 1.0, a minor version such as 0.3.0 may
need changes to your configuration. Then install it the way you installed
piqueld, as the dialog and `piquelctl` say:

- With the install script, select **Update** next to **Newest build** in
  the **Updates** dialog and confirm with **Update piqueld**. Or run:

  ```console
  piquelctl update apply
  ```

  The host's updater downloads the newest build of your channel, checks it
  against its checksum and checks your configuration with it. Then it
  restarts piqueld on it, and waits until the daemon answers. If the daemon
  doesn't start, it goes back to the version you ran. When the new version
  had already updated the database, it first restores the backup the new
  version took before, with `piqueld restore-compatible`, which keeps the
  state it replaces in a `rolled-back-<time>` directory of the data
  directory, so nothing is lost.

  Keep the dashboard open. The dialog shows the current step and elapsed
  time, including while piqueld restarts. You can't close it or use the
  rest of the dashboard during an update, rollback or restore. If the
  dashboard detects a run started elsewhere, it opens the dialog too.
  If the updater hasn't started after two minutes, you can close the
  dialog and check `journalctl -u piqueld-update` on the host. A database
  restore keeps piqueld offline while it copies the backup.

  On success the dashboard reloads automatically. On failure the dialog
  shows what went wrong. Select **Back to updates** to review the available
  builds or close the dialog to return to the dashboard. **Last update**
  keeps the result. `piquelctl` waits for the result too. Destinations
  receiving the **Installed updates** or **Failed updates**
  [notification categories](notifications.md) get the result however you
  started the update.

  The updater downloads the build from its GitHub release. On the host,
  `sudo piqueld update` does the same, and also reads the archive a mirror at
  `updates.feed_url` names. Add `--version` to
  install another published version, such as `--version 0.3.0`, and `--from`
  to install from a directory holding a release's archive and `SHA256SUMS`,
  such as on a host without internet access.
- On NixOS with [managed updates](../reference/nixos.md#update-without-rebuilding),
  as with the install script, or by updating the flake to a newer version
  and rebuilding.
- On NixOS otherwise, follow the channel's tag with the flake input, as in
  [choose a channel](#choose-a-channel), update it in the flake holding the
  host's configuration, then rebuild the host:

  ```console
  nix flake update piqueld
  sudo nixos-rebuild switch
  ```

Before a new version updates the database, the daemon backs up its data; see
[backups and upgrades](backups.md#upgrade).

## Go back to the previous version

With the install script, an update keeps the version it replaced. Open
**Rollback and backups** in the **Updates** dialog to see it under
**Previous build**. Select **Roll back** to restart piqueld on that build,
or run the following command.

```console
piquelctl update rollback
```

On the host, `sudo piqueld update rollback` does the same.

Before going back to a build that only reads the
[Git checkout limit](../reference/configuration.md#git-checkouts) from
`[checkouts]`, check `piquelctl settings get checkouts.max_bytes`. To keep
that limit, set `max_bytes` under `[checkouts]` in the configuration the
older build will use. Remove any `[settings.checkouts]` section, which the
older build rejects. Without the file pin, that build uses 4 GiB even if
you saved a lower limit through the dashboard or API.

Older builds that only read [container telemetry](telemetry.md) from
`[telemetry]` ignore a saved `telemetry.containers` value and reject
`[settings.telemetry]`. Remove that section before rolling back. To keep
container export off, set `containers = false` under `[telemetry]` in the
older build's configuration. Otherwise it defaults to on.

Older builds read `enabled = false` under `[tailscale]` and
`[ingress.tunnel]` as unset, so they start a node or tunnel saved in
Settings. To keep one off, forget it before rolling back:
`piquelctl tailnet disconnect` for the node, or
`piquelctl tunnel forget <id>` for the tunnel, once public traffic is off.

Once an update runs, piqueld deletes the versions older than the one it
replaced. It keeps them when the version it replaced didn't answer before the
update, such as after an interrupted one, as an older version may then be the
last that worked. The update's log names them, and the next update that
replaces a version that answers deletes them. To go back to one, such as 0.2.0,
point `previous` at it, then roll back, on the host:

```console
sudo ln -sfn 0.2.0 /usr/local/lib/piqueld/previous
sudo piqueld update rollback
```

With NixOS's managed updates, the link is `/var/lib/piqueld-builds/previous`.
If a newer version updated the database since, 0.2.0 can't read it: it doesn't
start, and the rollback goes back to the version you ran.

Rollback is refused when the version you run took the newest backup before updating
the database, which older versions can't read, and `piquelctl` names that
backup. Then go forward instead with `piqueld update --version`, or restore
that backup, which goes back to the previous version too; see
[restore a backup](#restore-a-backup). The dialog's **Roll back** button
offers that restore itself, saying when the backup was taken, before it
discards every change since. With NixOS's
managed updates, a rollback from the first update returns to the module's
package, which the dialog shows as **the NixOS module's package** and
`piquelctl update status` as `package`, and it refuses to go back to a build
older than the package, which would run instead. While the package runs
instead of the installed build, such as after a flake update, there is no
previous build: roll back the system to go back. On NixOS otherwise, roll
back the system: `sudo nixos-rebuild switch --rollback`.

## Restore a backup

Before a new version updates the database, the daemon backs up its data
directory, and keeps the newest three such
[pre-migration backups](backups.md#upgrade). The **Updates** dialog and
`piquelctl update status` list them, newest first, each with when it was
taken and the version that took it.
Restoring one returns the database to that moment, and **discards every
change since**: the state it replaces is kept in a `rolled-back-<time>`
directory of the data directory, not deleted. That includes the
[audit trail](audit.md) since the backup, with the record of the restore
itself, so `piquelctl audit` no longer shows them.

With the install script or NixOS's managed updates, expand **Rollback and backups** and select **Restore** on a
backup's row, or run the command below; both ask you to confirm, and
`--yes` skips the question in a script:

```console
piquelctl update restore pre-41-1796300897000
```

On the host, `sudo piqueld update restore pre-41-1796300897000` does the
same. When the backup is the newest, which the version you run took, and the
previous version is older, the previous version starts on it, as a rollback
would; otherwise the version you run starts on it, and updates the database
again.

Going back to the previous version needs a filesystem that can exchange two
links in one step. On one that can't, such as ZFS before 2.2, the restore is
refused before it changes anything: [go back by hand](#go-back-by-hand).

The first update of an installation from before piqueld updated itself keeps
the old binaries as `previous`. They have no `piqueld update`, so after going
back to them, run the install script again to go forward.

## Go back by hand

piqueld remembers the version it runs and the one before as two links,
`current` and `previous`, in `/usr/local/lib/piqueld`, or in
`/var/lib/piqueld-builds` with NixOS's managed updates. A rollback exchanges
them in one step. Some filesystems can't, such as ZFS before 2.2. There,
stopping part way could lose the last version that worked, so piqueld refuses,
and changes nothing, when you:

- roll back, or install the previous version again, while the version you run
  doesn't answer, such as after an interrupted update;
- restore a backup that goes back to the previous version.

Updating to another version works there, and so do rolling back and installing
the previous version again while piqueld answers.

If piqueld refused, first find out why the version you run doesn't start, with
`journalctl -u piqueld`. To go back anyway, exchange the links yourself, on the
host:

1. See which versions they name, `current` first:

   ```console
   readlink /usr/local/lib/piqueld/current /usr/local/lib/piqueld/previous
   ```

   ```text
   0.3.0
   0.2.0
   ```

2. Swap the two versions, `current` first:

   ```console
   sudo ln -sfn 0.2.0 /usr/local/lib/piqueld/current
   sudo ln -sfn 0.3.0 /usr/local/lib/piqueld/previous
   ```

3. If the newer version updated the database, restore the backup it took
   before, which discards every change since, and starts the older version:

   ```console
   sudo piqueld update restore pre-41-1796300897000
   ```

   Otherwise, restart piqueld:

   ```console
   sudo systemctl restart piqueld
   ```

## Troubleshooting

- **The dialog is waiting for piqueld to restart.** It keeps checking
  automatically. If piqueld hasn't answered after two minutes, run
  `journalctl -u piqueld-update` on the host to see how far the updater got.
- **Only the release link appears for an update.** You can still install it.
  If you use a mirror, copy `stable-notes.json` or `nightly-notes.json`
  alongside the matching channel feed, then select **Check now**.
- **The last check failed.** The dialog and `piquelctl update status` say why,
  and `piquelctl update check` exits with an error. piqueld tries again ten
  minutes later, then less often while it keeps failing, but never less often
  than `updates.check_interval_minutes` says. piqueld reads the
  channel's feed from GitHub, at
  [`updates.feed_url`](../reference/configuration-settings.md); allow the host
  to reach `raw.githubusercontent.com` over HTTPS, or point it at a mirror.
- **The dashboard or `piquelctl` says piqueld updates itself only where the
  install script set it up, or with NixOS's managed updates.** Install the
  update the way you installed piqueld, as the dialog says.
- **The dashboard or `piquelctl` says this host lacks the units that apply
  updates.** It was installed before piqueld could update itself: run the
  install script again once, which installs them.
- **The update says restoring the backup failed.** The new version didn't
  start after updating the database, and the restore that goes back failed
  too, such as on a full disk. That version stays installed, as the previous
  one can't read the database. Read why with `journalctl -u piqueld` and fix
  the cause, then run `sudo piqueld update restore <backup>` with the backup
  it names, which restores it and goes back to the previous version. If the
  message has you run `sudo ln` first, do so: see
  [go back by hand](#go-back-by-hand).
- **A run shows as running, then as failed after 30 minutes.** The updater
  couldn't record how the run ended, such as on a full disk. The update,
  rollback or restore may have succeeded, even though you get a failure
  notification and `piquelctl` exits with code 6.

  Check which version runs before you retry. A second rollback switches back
  to the version you just left.

  1. Run `piquelctl update status`, or read **Running** in the **Updates**
     dialog.
  2. On the host, see how the run ended. For a run you started from the
     dashboard or with `piquelctl`, read `journalctl -u piqueld-update`. For
     `sudo piqueld update`, read the command's own output and exit code.
  3. Free up disk space before the next run.
- **You want no checks**, such as on a host without internet access. Turn off
  the daemon setting `updates.check`, on **Settings** or with
  `piquelctl settings set updates.check false`. **Check now** and
  `piquelctl update check` still check on request.

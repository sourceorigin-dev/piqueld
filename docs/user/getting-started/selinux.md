# Checking SELinux access

On Fedora and Bazzite, a running daemon can answer `piquelctl status` while
SELinux blocks the dashboard or a connector. Keep SELinux enforcing. Retry
the failing step once, then run `sudo piqueld doctor` on the host. It checks
the labels on the installed binary, gateway mounts, telemetry receiver
directories and existing `otlp.sock` sockets. It also checks the running
service's SELinux context and Caddy's permission to connect to it.

The command asks the daemon for the installation checks in `piquelctl doctor`
and for deployment readiness. If one request fails, you still see the
results of the other. The command exits nonzero if a check fails,
the dashboard HTTPS probe warns or the daemon cannot answer.

The socket check needs `selinux_check_access` from `libselinux-utils`. It
tests the policy for a process in `container_t`. The real container also
needs the mount and file permissions. The label checks compare against
piqueld's optional policy. If you maintain your own policy, compare the
results with the rules you intended.

For details, or on an older release, run these commands.

```console
getenforce
ps -C piqueld -o label,pid
ls -Z "$(readlink -f /usr/local/bin/piqueld)"
sudo ausearch -m AVC -ts recent -i
```

Look for a denial at the time of the failure. Match the process and path
before changing policy. A successful `curl` in your shell tests a different
SELinux domain from the service.

| What failed | What to look for |
| --- | --- |
| DNS provider checks or Docker access | piqueld running as `init_t` from a binary labelled `lib_t`, with `name_connect` or `connectto` denied |
| Caddy starting | `caddy` denied a read of `autosave.json` |
| The apps node or Cloudflare Tunnel starting | `tailscaled` denied a write to `run`, or `cloudflared` denied a read under `ingress/tunnel` |
| A telemetry receiver starting | The collector denied a write under `telemetry` when creating `otlp.sock` |
| The custom dashboard showing **Waiting for the dashboard** or a client getting HTTP 502 | `caddy` denied `connectto` on `dashboard.sock` even with the file labelled `container_file_t` |

The last check is between two processes. Changing file permissions or
relabelling the socket alone cannot grant it. If there are no matching
denials, run `sudo piquelctl doctor` and check the failing component before
changing SELinux.

## Install the optional policy

This policy targets the [script installation](install.md#install-with-the-script)
with the default data directory, Fedora's targeted policy and
`container-selinux`. Review the
[policy and service override](https://github.com/sourceorigin-dev/piqueld/tree/main/apps/piqueld/selinux)
before installing. The daemon runs in its own **unconfined** service domain,
`piqueld_t`. Processes in `container_t` can connect to its Unix stream sockets
if they can reach them and have permission. Keep the data directory private
and mount only the gateway's control directory into Caddy. The policy labels
the gateway and telemetry receiver directories for container access. The
tunnel gets a read-only label. The database keeps its host label.

On Fedora 45 and Bazzite 45, the interactive installer offers the bundled
policy before the service starts. Answer `y` to install it. A blank answer
declines. An unattended install with `--yes` skips the offer.

For an existing script installation, run the following command on the host.
It describes the permissions and asks for confirmation before installing
the module, adding a systemd override, resetting the gateway and telemetry
labels and restarting piqueld. This replaces any custom security ranges on
those mounts.

```console
sudo piqueld doctor --fix
```

Once piqueld starts, run `sudo piqueld doctor` again. Restart any connector
that was already waiting for a missing socket. Check the original URL.
The repair leaves your DNS records, credentials and Docker groups alone.
If the release lacks the module, rerun the latest installer. For a custom
data directory, another policy type or a different Fedora release, review
the host's policy with its administrator.

## Install by hand

On Fedora 45, use the module in the checked release archive. The installer
copies it and the override to `/usr/local/lib/piqueld/current`. Change to
that directory and skip to the install command below.

To build your own module from a checkout of piqueld, run `cd apps/piqueld/selinux`. With `make` and
`selinux-policy-devel` installed, build the module as yourself.

```console
make NAME=targeted -f /usr/share/selinux/devel/Makefile piqueld.pp
```

On an image-based host such as Bazzite, you can build it with rootless
Podman instead. Use the Fedora release your host is based on. This example
uses Fedora 45 and passes only the two source files into the container.

```sh
tar -cf - piqueld.te piqueld.fc | podman run --rm -i registry.fedoraproject.org/fedora:45 sh -ec '
    cd "$(mktemp -d)"
    dnf -y install make selinux-policy-devel tar </dev/null >&2
    tar -xf -
    make NAME=targeted -f /usr/share/selinux/devel/Makefile piqueld.pp >&2
    cat piqueld.pp
' >piqueld.pp
```

After a successful build, install the module and the systemd override.
The override checks the active binary and ingress labels at each start,
including after an update or rollback. The commands below use `-F` to replace
previous container labels, including any custom security ranges.

```sh
sudo semodule -i piqueld.pp &&
  sudo install -Dm644 selinux.conf /etc/systemd/system/piqueld.service.d/selinux.conf &&
  sudo restorecon -RFxi /var/lib/piqueld/ingress /var/lib/piqueld/telemetry &&
  sudo systemctl daemon-reload
```

For a new installation, [run the installer](install.md#install-with-the-script).
For an existing installation, run `sudo systemctl restart piqueld`. Check
that `ps -C piqueld -o label,pid` shows `piqueld_t`. If a connector was
already waiting for a socket when access failed, restart just that connector
in Docker. Retry the original request, then check for fresh denials.
Keep login links, keys and credentials out of support messages.

## After restoring a backup by hand

After [restoring the files](../operations/backups.md#roll-back-by-hand)
and before starting piqueld, run this on the host. A copy can preserve old
container labels that the normal startup check leaves alone.

```console
sudo restorecon -RFxi /var/lib/piqueld/ingress /var/lib/piqueld/telemetry
```

## Remove the policy

Run `sudo piqueld doctor --remove` on the host to review the removal and
restart piqueld. This interrupts dashboard access. Access that depended on
the policy may fail again. For provisioning, `--fix --yes` and
`--remove --yes` on `piqueld doctor` confirm the specified change.

If restoring labels fails, piqueld stays stopped and keeps the override.
Fix the reported error and rerun `sudo piqueld doctor --remove`. The command
can finish even if the previous attempt already removed the module.

For a manual installation or a build without the doctor command, remove
the override and module and restore the host's default labels by hand.

```sh
sudo systemctl stop piqueld &&
  sudo rm /etc/systemd/system/piqueld.service.d/selinux.conf &&
  sudo systemctl daemon-reload &&
  sudo semodule -r piqueld &&
  sudo restorecon -RFxi /usr/local/lib/piqueld /var/lib/piqueld/ingress /var/lib/piqueld/telemetry &&
  sudo systemctl start piqueld
```

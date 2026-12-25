# Pulling from a private registry

Deploy images from a private container registry, such as a private package on
GitHub Container Registry (`ghcr.io`), by giving piqueld a login for it.
Your manifests don't change: a service still names its image, such as
`ghcr.io/example/api:1.4`.

Every pull of an application's image from that registry sends the login:

- preparing a deployment, which resolves each image to its digest;
- pulling an image again when you [promote a release](environments.md),
  [restore a deployment](restore.md), or an
  [automatic rollback](../reference/manifest.md#rollback) runs, and the host no longer has it;
- Swarm starting the tasks of a service or job.

[Builds](git-builds.md) don't use these logins, and neither do the images
piqueld runs for itself, such as its gateway.

A login belongs to a registry host, as image references name it:

| Image | Registry host |
| --- | --- |
| `ghcr.io/example/api:1.4` | `ghcr.io` |
| `registry.example.com:5000/team/app` | `registry.example.com:5000` |
| `nginx:1.27`, `example/app` | `docker.io` (Docker Hub) |

A registry host has a dot or a port, or is `localhost`. In `example/app`,
`example` is a Docker Hub account, not a registry.

## Before you start

- Adding, changing or deleting a login needs `settings:manage`. Listing them
  needs `system:read` or `settings:manage` (see
  [permissions](../accounts/permissions.md)).
- You need a username and a password for the registry. Use an access token
  with read-only access where the registry offers one, such as a GitHub
  personal access token with the `read:packages` scope.

## Add a login

piqueld checks a login with the registry before it stores it, and refuses one
the registry refuses. It stores the password encrypted, never shows it again,
and uses the login for the next pulls and services, without a restart.

### In the dashboard

1. Open **Settings** under System, then the **Connections** tab.
2. In **Container registries**, select **Add login**.
3. Enter the **Registry**, such as `ghcr.io`, the **Username**, and the
   **Password or access token**.
4. Select **Save login**.

![The Container registries card of the Settings page's Connections tab: docker.io, as example-hub, set in the configuration file, without buttons, and ghcr.io, as example-bot, stored, with Edit and Delete buttons](../../images/applications/registry-logins.png)

The card lists each login with its registry and username, never its
password. To change the username or the password, select **Edit** beside
it. Leave the password empty to keep the current one.

### With piquelctl

```console
piquelctl registry set ghcr.io --username example-bot
```

On a terminal, `piquelctl` asks for the password without showing it. In a
script, pass it on stdin or in a file, so it never appears in your shell
history or the process list:

```console
printf '%s' "$GHCR_TOKEN" | piquelctl registry set ghcr.io --username example-bot
piquelctl registry set ghcr.io --username example-bot --password-file ghcr-token
```

To change only the username, add `--keep-password`.

List the logins, the configuration file's first:

```console
piquelctl registry list
```

```text
docker.io: example-hub (configuration file)
ghcr.io: example-bot (stored)
```

### In the configuration file

To keep a login with the host's configuration, add a `[[registries]]` table
to the daemon's [configuration file](../reference/configuration.md#registry-logins)
for each registry, with the password in a separate
[credential file](../reference/configuration.md#credential-files), then
restart the daemon:

```toml
[[registries]]
host = "ghcr.io"
username = "example-bot"
password_file = "/run/secrets/ghcr-token"
```

On NixOS, declare it in the [module](../reference/nixos.md), which passes
the password file to piqueld as a systemd credential, so an agenix or
sops-nix secret works:

```nix
services.piqueld.settings.registries = [
  {
    host = "ghcr.io";
    username = "example-bot";
    password_file = config.age.secrets.ghcr-token.path;
  }
];
```

The file pins its hosts. The dashboard, `piquelctl` and the API show such a
login as set in the configuration file, and can't change it. A login stored
for the same host is kept, unused, and applies again once the file no longer
sets the host. Logins for other hosts can still be added from the dashboard
or `piquelctl`.

## Delete a login

In the dashboard, select **Delete** beside the login, then confirm. With
`piquelctl`:

```console
piquelctl registry delete ghcr.io
```

Pulls from the registry then send no login. A service already running keeps
the login Swarm started it with until its next deployment.

For a host the configuration file sets, this deletes the stored login it
keeps unused, shown as **Delete saved**, and the file's login stays in use.
Remove the file's table and restart to stop using it.

## Check that it works

Deploy an environment that uses an image from the registry:

```console
piquelctl env deploy example production
```

The deployment resolves the image and goes on to roll it out. Every change
to a stored login is recorded in the [audit trail](../operations/audit.md)
as `registry_login_changed`, without the password.

## Troubleshooting

- **Saving fails with `registry_login_check_failed`.** The registry refused
  the login, or couldn't be reached. Check the host, the username and that
  the token hasn't expired, then save again.
- **The deployment fails with `image_resolution_rejected`.** Check the
  login's registry host against the image reference: `ghcr.io/example/api`
  needs a login for `ghcr.io`, and an image without a registry one for
  `docker.io`. Check that the token can read the image.
- **`integration_pinned`.** The configuration file sets this registry's
  login. Change it there, then restart the daemon.
- **`registry_host_invalid`.** Write the host as image references name it:
  lowercase, without `https://` or a path, such as `ghcr.io`.
- **A build can't pull a private base image.** Logins apply to application
  images, not to the base images a Dockerfile's `FROM` names during a
  [build](git-builds.md).
- **After recovering the secret key, pulls fail.** Stored logins are
  encrypted with the secret key, so
  [recovering from a lost key](../reference/configuration.md#recovering-from-a-lost-key)
  deletes them. Add them again.

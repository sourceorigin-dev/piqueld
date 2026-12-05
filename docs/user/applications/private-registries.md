# Pulling from a private registry

Deploy images from a private container registry, such as a private package on
GitHub Container Registry (`ghcr.io`), by giving piqueld a login for it.
Every pull of an application's image from that registry then sends the
login: deploying a service, and pulling an image again when you
[promote a release](environments.md) or [restore a deployment](restore.md)
and the host no longer has it. Your manifests don't change: a service still
names its image, such as `ghcr.io/example/api:1.4`. The images piqueld runs
for its own gateway pull without a login.

A login belongs to a registry host, as image references name it:

| Image | Registry host |
| --- | --- |
| `ghcr.io/example/api:1.4` | `ghcr.io` |
| `registry.example.com:5000/team/app` | `registry.example.com:5000` |
| `nginx:1.27`, `example/app` | `docker.io` (Docker Hub) |

A registry host has a dot or a port, or is `localhost`: in `example/app`,
`example` is a Docker Hub account, not a registry.

## Before you start

- Setting or deleting a login needs `settings:manage`; listing them needs
  `system:read` (see [permissions](../accounts/permissions.md)).
- A username and a password for the registry. Use an access token with
  read-only access where the registry offers one, such as a GitHub personal
  access token with the `read:packages` scope.

## Set a login from the dashboard

1. Open **Settings** under System.
2. In **Registry logins**, select **Add login**.
3. Enter the **Registry**, such as `ghcr.io`, the **Username**, and the
   **Password or access token**.
4. Select **Save login**.

![The Registry logins card of the Settings page: docker.io, as example-hub, set in the configuration file, without buttons, and ghcr.io, as example-bot, stored, with Replace and Delete buttons](../../images/applications/registry-logins.png)

The login is listed with its registry and username, never its password. To
change it, select **Replace** beside it, and enter the password again. To
remove it, select **Delete**.

## Set a login with piquelctl

```console
piquelctl registry set ghcr.io --username example-bot
```

`piquelctl` asks for the password without showing it. In a script, pipe it in
with `--password-stdin` instead, so it never appears in your shell history or
the process list:

```console
printf '%s' "$GHCR_TOKEN" | piquelctl registry set ghcr.io --username example-bot --password-stdin
```

List the logins, with where each comes from:

```console
piquelctl registry
```

```text
docker.io: example-hub (configuration file)
ghcr.io: example-bot (stored)
```

Delete one:

```console
piquelctl registry delete ghcr.io
```

## Set a login in the configuration file

To keep a login with the host's configuration, add a `[[registries]]` table to
the daemon's [configuration file](../reference/configuration.md#registry-logins)
for each registry, with the password in a separate
[credential file](../reference/configuration-settings.md#credential-file), then
restart the daemon:

```toml
[[registries]]
host = "ghcr.io"
username = "example-bot"
password_file = "/run/secrets/ghcr-token"
```

On NixOS, declare it in the [module](../reference/nixos.md), which passes the
password file to piqueld as a systemd credential, so an agenix or sops-nix
secret works:

```nix
services.piqueld.settings.registries = [
  {
    host = "ghcr.io";
    username = "example-bot";
    password_file = config.age.secrets.ghcr-token.path;
  }
];
```

The dashboard, `piquelctl` and the API show such a login as set in the
configuration file, and can't change or delete it. A login set from the
dashboard or `piquelctl` for the same registry stays stored, unused, and
applies again once the file no longer sets one.

## Check that it works

A change applies to the next pull, without a restart. Deploy an environment
that uses an image from the registry:

```console
piquelctl env deploy example production
```

The deployment pulls the image and goes on to roll it out. Every change to a
login is recorded in the [audit trail](../operations/audit.md), without the
password.

## Troubleshooting

- **The pull fails with `unauthorized` or `denied`.** Check the login's
  registry host against the image reference: `ghcr.io/example/api` needs a
  login for `ghcr.io`, and an image without a registry one for `docker.io`.
  Check that the token can read the image, then set the login again.
- **The password is right, but the registry refuses it.** A password with
  characters such as `~`, `?` or `>`, or with characters outside ASCII, may
  reach the registry altered, because of a bug in the Docker client library
  piqueld uses. Use an access token, which uses only letters, digits, `_`
  and `-`, or a password without those characters.
- **`registry_login_configured`.** The configuration file sets this
  registry's login. Change it there, then restart the daemon.
- **`registry_host_invalid`.** Write the host as image references name it:
  lowercase, without `https://` or a path, such as `ghcr.io`.
- **Builds from Git still can't pull a private base image.** Logins apply to
  image pulls, not to the base images a Dockerfile's `FROM` names during a
  [build](git-builds.md).
- **After recovering the secret key, pulls fail.** Stored logins are
  encrypted with the secret key, so
  [recovering from a lost key](../reference/configuration.md#recovering-from-a-lost-key)
  deletes them with the values it discards. Set them again.

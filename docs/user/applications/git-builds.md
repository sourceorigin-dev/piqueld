# Building images from Git

A service can build its image from a Git repository with a Dockerfile, instead
of pulling one from a registry. Each time you deploy, piqueld checks the
repository out and builds the image on the host, unless it already built that
commit.

Choose what belongs in Git. If you only need an image, follow this page.
To keep service settings alongside the code and deploy changes automatically,
[connect a repository manifest](deploy-on-push.md) instead.

## Check the build setup on iPhone

The **Server** tab lists **GitHub App**, **SSH repositories** and **Build
machine**. You need `system:read` or `settings:manage`.

- **Check with GitHub** asks where the app is installed and how its last
  delivery went.
- A repository that says **Needs host keys** can't be read until you add them.
- **Check again** tests the build machine and its registry, with
  `system:operate`. With `settings:manage` you can also
  [choose the builder and registry](build-machine.md#point-the-host-at-them).

## Before you start

- Run the `piquelctl` examples on a machine where you've
  [signed in](../getting-started/first-account.md#sign-piquelctl-in).
  For a remote server, keep `PIQUELD_URL` set in this shell or use a
  [connection profile](../reference/cli.md#connection-profiles).
- Creating an application needs `apps:create`. Changing it needs
  `apps:write` on it, and deploying it needs `apps:deploy`. Reading its build
  output needs `logs:read`; see
  [permissions](../accounts/permissions.md#grants).
- The host can reach the repository. Public repositories work as they are;
  private ones need the [GitHub App](github.md) or an SSH key. See
  [building from a private repository](#build-from-a-private-repository).
- The repository's URL is an `https://` or `ssh://` URL, the
  `[user@]host:path` form of an SSH URL, or a `file://` URL or path on the
  host. piqueld refuses `git://` and `http://` URLs, which aren't encrypted.
- The host's `docker` command has the Buildx plugin, which builds the images.
- You trust the repository. Its Dockerfile's instructions run on the host's
  Docker engine, or on the [build machine](build-machine.md) if the host has
  one.

## Build a service from a repository

This example builds
[docker/welcome-to-docker](https://github.com/docker/welcome-to-docker),
Docker's sample web page, whose repository has a Dockerfile at its root, as
the application `welcome`. Its service, `web`, builds branch `main`, and is
healthy once it answers on `/`, on port 3000.

### In the dashboard

1. Create the application `welcome`, and add a service named `web` to it, as
   in [deploying your first application](../getting-started/first-app.md#in-the-dashboard).
   Its image doesn't matter: the next step replaces it.
2. Open `web` on the application's **Services** tab. On its **Image &
   process** tab, select **Show** beside **Source & scaling**. Set
   **Source** to **Git
   repository with Dockerfile**.
3. Fill in **Repository** with
   `https://github.com/docker/welcome-to-docker.git`, **Branch** with `main`,
   and **Dockerfile path** with `Dockerfile`, then select **Save changes**.
   **Commit (optional)** pins a commit.

   ![The Source & scaling card of the web service: Source is "Git repository with Dockerfile", Repository is https://github.com/docker/welcome-to-docker.git, Branch is main, Commit (optional) is empty, and Dockerfile path is Dockerfile](../../images/applications/service-git-source.png)

4. On its **Rollout** tab, select **Show** beside **Health check**. Set
   **Check type** to
   **HTTP**, **Port** to `3000` and **Path** to `/`, then select **Save
   changes**.
5. On the application's page, select **Deploy to production**.

### On iPhone

1. Create the application with **+** on the **Apps** tab, tap **Manifest**, and
   add a service named `web` with **Add service**. Its image doesn't matter: the
   next step replaces it.
2. Tap `web`, then **Source**. Set **Comes from** to **Git repository**, fill in
   the repository's URL, and tap **Save source**.
3. Tap **Health check**, and set an HTTP request to port `3000`.
4. Open the environment and choose **Deploy** from its menu.

### With piquelctl

```console
piquelctl app create welcome
piquelctl app service add welcome web --git https://github.com/docker/welcome-to-docker.git --branch main
piquelctl app service health http welcome web 3000 --path /
piquelctl app deploy welcome
```

`piquelctl` waits for the build and the rollout, for up to 15 minutes.

To switch a service you already have to Git:

```console
piquelctl app service source git welcome web https://github.com/docker/welcome-to-docker.git --branch main
```

`source git` replaces the whole source. Any option you leave out goes back to
its default: branch `main`, Dockerfile `Dockerfile`, context `.`, and no
build arguments or target. To change one setting, use its own command, such
as `source branch`, `source dockerfile`, or `source context` for a repository
whose Dockerfile isn't at its root:

```console
piquelctl app service source branch welcome web main
piquelctl app service source dockerfile <app> <service> build/Dockerfile
piquelctl app service source context <app> <service> build
```

These commands only save the change. Deploy it with
`piquelctl app deploy welcome`, or add `--deploy` to the command.

### From a manifest

1. Save this manifest as `welcome.toml`:

   ```toml
   api_version = "piqueld.dev/v1alpha1"
   kind = "Application"

   [metadata]
   name = "welcome"

   [[spec.services]]
   name = "web"

   [spec.services.source]
   type = "git"

   [spec.services.source.repository]
   url = "https://github.com/docker/welcome-to-docker.git"
   branch = "main"

   [spec.services.source.build]
   type = "docker"
   dockerfile = "Dockerfile"

   [spec.services.healthcheck]
   type = "http"
   port = 3000
   path = "/"
   ```

   - `repository` names the repository and the branch to build.
   - `build` names the Dockerfile, relative to the root of the repository.
     The build context is the root too, unless you set `context`.

2. Save the manifest and deploy it:

   ```console
   piquelctl app apply --file welcome.toml --deploy
   ```

[Manifest settings](../reference/manifest-settings.md#specservicessource-table)
lists every setting of a source.

### How it builds

Each deployment checks out the latest commit of the branch and builds it.
Docker reuses the steps that didn't change, so later builds are faster, and
pulls base images, so they stay up to date. If the checkout or the build
fails, the deployment fails and the application keeps running what it ran
before.

When the application already built that commit with the same build settings,
the deployment reuses the image instead of building it. Deploying a change to
a secret, or to a variable no build argument uses, for example, builds
nothing. A reused image keeps the
base images it was built with: [build it again](#build-an-image-again) to pull
newer ones.

To build one exact commit instead, pin its full hash: fill in **Commit
(optional)** in the dashboard, or run:

```console
piquelctl app service source commit welcome web 68c1b9f87c41fb3fef2667e27149865c2f42d1eb
```

In the manifest, it is `commit` in `repository`:

```toml
[spec.services.source.repository]
url = "https://github.com/docker/welcome-to-docker.git"
branch = "main"
commit = "68c1b9f87c41fb3fef2667e27149865c2f42d1eb"
```

To follow the branch again, empty **Commit (optional)**, run
`piquelctl app service source commit welcome web --clear`, or remove `commit`.

## Build an image again

A deployment that rebuilds builds every service's image from Git, even one it
could reuse, and pulls base images again. Use it to pick up a newer base
image, such as a security fix, without a new commit.

- **In the dashboard,** select **Rebuild**, next to **Deploy to production**, on the
  application's page. It deploys the environment the page shows.
- **With `piquelctl`,** add `--rebuild` to `app deploy` or `env deploy`:

  ```console
  piquelctl app deploy welcome --rebuild
  ```

- **The manifest** has no setting for it: rebuilding is a choice you make for
  one deployment.

## Pass build arguments and choose a stage

A Dockerfile can read build arguments with `ARG`, and a multi-stage one can
build a stage other than the last. For a Dockerfile with an `ARG VERSION` and
a `runtime` stage:

- **In the dashboard,** open the service's **Image & process** tab and
  select **Show** on **Source & scaling**. Select
  **Add build argument** under **Build arguments (not secret)**, and fill in
  **Build target (optional)**.
- **On iPhone,** open the service's **Source**. Fill in **Stage (optional)**, or
  tap **Add build argument** once the service builds from a repository.
- **With `piquelctl`,** pass them to `source git`, which replaces the whole
  source:

  ```console
  piquelctl app service source git <app> <service> <url> \
    --branch main --build-arg VERSION=1.10 --target runtime
  ```

- **In the manifest,** add `args` and `target` to `build`:

  ```toml
  [spec.services.source.build]
  type = "docker"
  dockerfile = "Dockerfile"
  args = { VERSION = "1.10" }
  target = "runtime"
  ```

Build arguments aren't secret. Docker stores them in the image, and piqueld
shows them in the manifest and the build history. Give secrets to the running
service instead.

The `build` settings accept [variables](../reference/manifest.md#variables).
The `repository` settings don't: a variable there fails validation with
`variable_not_allowed`. An image built from a value that differs between
environments can't be promoted from one to the other. See
[keeping builds the same everywhere](environments.md#keep-builds-the-same-in-every-environment).

## Build from a private repository

piqueld reads a private repository on GitHub through its GitHub App, or any
private repository over SSH, with a key of its own or the daemon user's.

### Read private GitHub repositories with the GitHub App

1. [Connect the GitHub App](github.md#connect-the-github-app), and install it
   on the repository.

2. Use the repository's HTTPS URL, such as `https://github.com/example/notes`,
   as the service's repository: in **Repository** in the dashboard, with
   `piquelctl app service source url`, or as `url` in the manifest's
   `repository`.

piqueld reads the repository with a token GitHub issues to the app, which
can read only that repository. It uses the app only for
`https://github.com/<owner>/<repository>` URLs, with or without `.git`. It
adds no app credentials for other URLs, or for repositories the app isn't
installed on: Git reads those with whatever the daemon's user has, such as
the SSH key below, or anonymously.

### Read private repositories over SSH

Give each repository a read-only deploy key. Repositories on the same host
and port share the server keys you trust. Anyone who can choose a source
and deploy an application can use the configured repository. The deploy
key does not restrict which applications can use it.

#### On iPhone

On the **Server** tab, open **SSH repositories** and tap **+**, with
`settings:manage`. Enter the SSH address. For the first repository on a host,
enter its public server keys, one per line, each with its type and base64 data.
Check them against the host owner's published keys. Leave them empty to reuse
saved trust. Choose whether piqueld generates a deploy key or you import one
from Files, then save.

Open the repository and tap **Share public key**. Give that key read
access on the Git host, then tap **Check read access**.

- **Replace server keys** changes trust for every repository on the host and
  port.
- **Replace with a key from Files** sends a dedicated OpenSSH private key
  without a passphrase. Check read access before you retire the old key.
- **Remove saved key** forgets the deploy key. Remove it on the Git host too. A
  key from the daemon's configuration stays in use.

#### In the dashboard

1. Open **Settings → Connections → SSH repositories → Add repository**.
2. Enter the SSH URL you use in the application, such as
   `git@github.com:example/notes.git`.
3. For the first repository on a host, select **Read from host** or paste
   the server keys. Compare the fingerprints against a trusted source such
   as [GitHub's published fingerprints](https://docs.github.com/en/authentication/keeping-your-account-and-data-secure/githubs-ssh-key-fingerprints)
   and confirm the match. For another repository on the same host and
   port, leave **Trusted host keys** blank to reuse the verified keys.

   ![Add SSH repository with verified server keys](../../images/applications/ssh-host-add.png)

4. Leave **Private key** empty to generate an Ed25519 key or paste an
   OpenSSH private key without a passphrase. Select **Save**.
5. The saved row opens to show **Keys and access**. Copy the public
   deploy key and grant it read access to that repository. On GitHub,
   use **Settings → Deploy keys** in the repository.

   ![SSH repository with its deploy key and server fingerprints](../../images/applications/ssh-hosts.png)

6. Select **Check access**. piqueld confirms whether the deploy key can
   read the repository. Use the same URL in the application dashboard,
   CLI or manifest.

Select a repository to see its keys and actions. **Pinned** means the
configuration file sets the deploy key. **Host keys pinned** means you
can still change the deploy key with **Edit**. Replacing server
keys changes trust for every managed repository on that host and port.
**Remove** deletes only the selected deploy key. Removing the last saved
repository on a host also clears its saved trust.

#### With piquelctl

```console
piquelctl --json ssh-repositories scan github.com > github-host.json
jq -r '.[].fingerprint' github-host.json
```

Compare the fingerprints with the server's published values before using
the same scan to connect both repositories.

```console
jq -r '.[].key' github-host.json > github-host-keys
piquelctl ssh-repositories set git@github.com:example/notes.git --host-keys-file github-host-keys
piquelctl ssh-repositories set git@github.com:example/website.git
```

Grant each public key read access to its repository. Run
`piquelctl ssh-repositories check git@github.com:example/notes.git` to
check the first one. Use `list` to see the keys or `remove <url>` to remove one.

#### In the configuration file

Declare the server once and give each repository its own key file.

```toml
[[checkouts.ssh_hosts]]
host = "github.com"
host_keys = ["ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIOMqqnkVzrm0SdG6UOoqKLsabgH5C9okWi0dh2l9GKJl"]

[[checkouts.ssh_repositories]]
repository = "git@github.com:example/notes.git"
private_key_file = "/run/agenix/notes-deploy-key"

[[checkouts.ssh_repositories]]
repository = "git@github.com:example/website.git"
private_key_file = "/run/agenix/website-deploy-key"
```

On NixOS the module passes each private key as a systemd credential.
piqueld validates the files at startup. Fix missing or invalid keys on
the host before restarting. A configured key overrides a saved key for
the same repository. Removing the pin restores the saved key. If removing
a server pin leaves no saved trust, verify the host before using it again.

Before choosing credentials, piqueld resolves Git URL rewrites for the
checkout or snapshot directory. A rewrite away from a managed repository
fails. Matching includes the SSH login, host, port and path. Use the same
spelling for the path, including any `.git` suffix. On self-hosted servers
a relative path can differ from an absolute one. Git treats
`ssh://git@server/~/repo` and `git@server:~/repo` as the same remote path.

Managed repositories use only their deploy key and trusted host keys.
Other repositories retain the daemon user's SSH settings.

#### Use the daemon user's SSH key

For an unmanaged repository, Git uses a key belonging to the daemon's user,
`piqueld`. Run these commands on the host. They use `/var/lib/piqueld`, the
user's home directory when piqueld is
[installed](../getting-started/install.md) as described.

1. Create a key without a passphrase:

   ```console
   sudo -u piqueld mkdir -p -m 700 /var/lib/piqueld/.ssh
   sudo -u piqueld ssh-keygen -t ed25519 -N '' -C piqueld -f /var/lib/piqueld/.ssh/id_ed25519
   ```

   Git runs without a terminal, so it can't ask for a passphrase.

2. Give the key read access to the repository. On GitHub, open the
   repository's **Settings**, then **Deploy keys**, and add the contents of
   `/var/lib/piqueld/.ssh/id_ed25519.pub`, without write access.

   GitHub accepts a deploy key on one repository only. To read several,
   add the key to a GitHub account that can read them all instead.

3. Connect once, so that SSH records the server's host key:

   ```console
   sudo -u piqueld ssh -T git@github.com
   ```

   Check that the fingerprint SSH shows matches the server's published one,
   such as [GitHub's](https://docs.github.com/en/authentication/keeping-your-account-and-data-secure/githubs-ssh-key-fingerprints),
   and answer `yes`. Git can't answer that question later.

4. Use the repository's SSH URL, such as `git@github.com:example/notes.git`,
   as the service's repository: in **Repository** in the dashboard, with
   `piquelctl app service source url`, or as `url` in the manifest's
   `repository`.

Git uses the daemon user's `~/.ssh` and `~/.gitconfig`, but not the host's
`/etc/gitconfig`. piqueld refuses credentials written in a URL, such as
`https://token@github.com/…`.

## Build from the manifest's own repository

When piqueld reads an application's manifest from Git, as described in
[deploying on push](deploy-on-push.md), its services can build from that same
repository. In the dashboard, set the service's **Source** to **Manifest
repository with Dockerfile**. With `piquelctl`, pass `self` instead of the
repository's URL:

```console
piquelctl app service source git blog web self
```

`piquelctl app service add blog worker --git self` adds a service that builds
from it. In the manifest:

```toml
[spec.services.source]
type = "git"
repository = "self"

[spec.services.source.build]
type = "docker"
dockerfile = "Dockerfile"
```

The service builds the commit the manifest was read from, so a deployment's
manifest and images always come from one commit. It has no branch or commit
of its own. Each environment builds the branch it follows.

If you give several services the same repository URL and branch, piqueld
resolves the branch once per deployment. When the manifest follows that
branch too, those services build the manifest commit. Use `self` to build
from a [local preview](previews.md) or to follow the manifest when you
switch branches.

## Check that it works

piqueld records every build, whether it succeeds or fails. In the dashboard,
**Builds** in the sidebar lists the builds of every application, and an
application's **Releases** tab lists its own under **Builds**. Select a build
to see the commit it built, the image it produced, and its output. A build
that built its image also shows how:

- **Built on**: this host, or the build machine, with its address if you
  hold `system:read`.
- **Platform**: the platform it built the image for, such as `linux/amd64`.
- **Base images**: every image the build pulled, its `FROM` and
  `COPY --from` images and its `# syntax` frontend, pinned to the digest it
  used. A `FROM` tag can move between builds; the digest says which image
  this build started from.

![The builds of welcome, on its Releases tab, with build #1 of its web service expanded: it succeeded in 51.3 seconds, and lists the repository https://github.com/docker/welcome-to-docker.git (main), the Dockerfile, the commit it resolved, the image it produced, that it was built on this host for linux/amd64, and its base image node:22-alpine pinned to a digest](../../images/applications/build-output.png)

With `piquelctl`, `app show` lists each service's source:

```console
$ piquelctl app show welcome
welcome (app-01a16d91fb2c7b93bfe138a7d95dc56f)

Configuration revision: 1
Environment: production (env-01a16d91fb2c7b93bfe138a7d95dc560): ready, deploys from saved

Service: web
  Replicas: 1
  Source: git https://github.com/docker/welcome-to-docker.git (main)
```

List the application's builds:

```console
$ piquelctl build list --app welcome
1  env-01a16d91fb2c7b93bfe138a7d95dc560  web  succeeded  2026-10-24 11:00:46Z  on the host (linux/amd64)
    from node:22-alpine@sha256:<64 hex>
```

Each line is a build: its number, the environment's ID, the service, its
state, and when it started, in UTC. A build that built an image ends with
where it ran, `on the host` or `on the build machine` (see
[Build machine](../reference/configuration.md#build-machine)), followed by
the build machine's address if you hold `system:read`, and the platform. The
lines under it name its base images, each pinned to the digest the build
used. A build that reused an image ends with `reused #<number>` instead, the
build that produced it, and the dashboard marks it **Reused**. Older
builds may show neither.
`--json` prints them as each build's `provenance`. Read a build's output by
its number:

```console
piquelctl build logs 1
```

It prints the latest output. When there is more, its last line,
`Info: Load older output with --before <offset>`, gives the option that
prints the earlier part.

## Troubleshooting

- **The deployment fails with `git_build_failed`.** The checkout or the build
  failed. Its output ends with the error: open the build on the **Builds**
  page, or run `piquelctl build logs`. Fix the repository or the source's
  settings, then deploy again. `piquelctl` suggests `env reconcile`, which
  retries the same deployment: it only helps when the cause was temporary,
  such as the network.
- **The deployment fails with `preparation_timeout`.** A deployment has
  `reconciliation.prepare_timeout_seconds`, 300 seconds by default, to check
  out and build its services. Images build one at a time unless
  [`build.parallel`](../reference/daemon-settings.md#buildparallel)
  says otherwise, and the time spent waiting for other builds counts too.
  Raise
  [`reconciliation.prepare_timeout_seconds`](../reference/daemon-settings.md#reconciliationprepare_timeout_seconds)
  or `build.parallel` with `piquelctl settings set` or on the dashboard's
  **Settings** page.
- **`piquelctl` times out, but the build goes on.** The command stopped
  waiting, not the deployment, and exited with code 4. Follow the deployment
  on the **Builds** page or with `piquelctl env wait welcome`, or
  give `piquelctl` a longer `--wait-timeout`.
- **The build output says `could not read Username for
  'https://github.com'`.** The repository is private, and piqueld has no
  token for it. If no [GitHub App](github.md) is connected,
  [connect one](github.md#connect-the-github-app) and install it on the
  repository. If it is connected, [add the
  repository](github.md#change-the-repositories-it-reads). Then deploy again.
  After you add a repository, piqueld can take a minute to notice.
- **The deployment fails with `authenticate to GitHub as the GitHub App`.**
  piqueld couldn't get a token for the repository: GitHub was unreachable, or
  refused the app. The daemon's log says which. Check that the app still
  exists on GitHub. If it was deleted, disconnect it and connect a new one.
- **The build output says `Permission denied (publickey)` or `Host key
  verification failed`.** The daemon's user has no key the server accepts, or
  doesn't know the server's host key yet. Follow
  [building from a private repository](#build-from-a-private-repository). For
  a saved SSH repository, check that its public key can read the repository and
  that the server's keys are among its trusted host keys. **Check access**
  in **Settings** says whether Git could list the repository, and the
  daemon's log has Git's output.
- **Validation fails with `git_credentials_inline`.** The repository URL is an
  HTTP or HTTPS URL with a user name or token in it, or has a password. Use an
  SSH URL, such as `git@github.com:example/notes.git`, and a key instead.
- **Validation fails with `git_transport_not_allowed`.** The repository URL
  isn't an `https://` or `ssh://` URL, `[user@]host:path`, or a `file://` URL
  or path on the host. piqueld refuses `git://` and `http://` because anyone
  between the host and the server could replace the code they fetch. Use the
  repository's `https://` or SSH URL, with its scheme in lower case.
- **The build output says `transport 'http' not allowed`,** or names `git`,
  or says `Protocol "http" is disabled`. A rule in the daemon user's
  `~/.gitconfig` rewrites the repository's URL to an unencrypted one, or the
  server redirects to one, and Git refuses it. Rewrite it to an `https://` or
  SSH URL instead.
- **The deployment fails with `builder_unavailable`.** The host has a [build
  machine](../reference/configuration.md#build-machine) that could not be
  registered or failed a check. Read the build output and follow the
  [troubleshooting steps](build-machine.md#troubleshooting), then deploy
  again or run `piquelctl env reconcile <app> <environment>`.
- **A Git setting of the host doesn't apply,** such as a rule rewriting
  GitHub URLs to SSH. Git ignores `/etc/gitconfig`: add the setting to the
  daemon user's `~/.gitconfig`.
- **A large repository fails to check out.** Checkouts must fit in
  [`checkouts.max_bytes`](../reference/daemon-settings.md#checkoutsmax_bytes), 4 GiB
  by default, and hold at most 500,000 files and directories. piqueld doesn't
  fetch Git submodules or Git LFS files.
- **The build output skips part of its middle.** piqueld keeps 4 MiB of each
  build's output for 30 days. Of longer output, it keeps the first 2 MiB and
  the end. Between them, a note says how many bytes it left out, when the note
  fits within the limit: a limit of a few hundred bytes leaves it out. The end
  shows once the build ends.
  [`build_history.log_max_bytes`](../reference/daemon-settings.md#build_historylog_max_bytes)
  and
  [`build_history.log_retention_days`](../reference/daemon-settings.md#build_historylog_retention_days)
  change that, with `piquelctl settings set` or on the dashboard's
  **Settings** page.

# Quickstart

This page walks you through deploying an application to your worktree's own
piqueld, then deleting it. Every command runs in the worktree, against its
[development instance](development.md), which has its own Docker engine.

## Before you start

- The Rust toolchain that [getting started](getting-started.md) describes.
- A Docker Engine on the host that your user can reach. The instance runs its
  own engine in a privileged container on it.

Use `just ctl` throughout. Bare `piquelctl` can use your normal profile
and change a different server.

## Start the instance

```console
just dev start
```

The first build compiles the daemon and the dashboard, which takes a few
minutes. The command prints the dashboard's URL once the instance is ready.

The instance runs as your user, so `just ctl` acts as the
[host operator](../user/accounts/recovery.md#the-host-operator) without
signing in. To sign the browser in:

```console
just ctl sign-in-link
```

The command prints a one-time link: open it in the browser.

## Deploy an application

Run `just ctl app show basic-website`. If that application exists, copy
`examples/basic-website.toml` and change `name` under `[metadata]` in the
copy to an unused name. Use the copy's path and the new application name
throughout, including cleanup.

1. Preview what the manifest would change:

   ```console
   just ctl app plan --file examples/basic-website.toml
   ```

   [`examples/basic-website.toml`](https://github.com/sourceorigin-dev/piqueld/blob/main/examples/basic-website.toml)
   runs one `nginx:alpine` replica with an HTTP health check.

2. Save the manifest and deploy it:

   ```console
   just ctl app apply --file examples/basic-website.toml --expected-generation 0 --deploy --yes
   ```

   `--expected-generation 0` requires a new application. If the name
   is taken, choose another and repeat the plan. The command waits
   for deployment to finish. Without `--deploy`, it only saves the manifest.

3. Show the application and its `production` environment:

   ```console
   just ctl app show basic-website
   ```

Look for `ready` next to `production`. In the dashboard open
**Applications** → **basic-website** → **production** and check **Observed
services**. If the deployment fails, inspect the [logs](development.md#logs)
and the [timeline](../user/dashboard.md#deployment-timelines). After you edit the daemon or
the dashboard, run `just dev wait`, then reload the page.

## Operate it

Deploy again, repair drift, and read the application's history:

```console
just ctl app deploy basic-website --yes
just ctl app reconcile basic-website --yes
just ctl event --app basic-website
```

Add a second environment and deploy it:

```console
just ctl env create basic-website staging --yes
just ctl env deploy basic-website staging --yes
```

With more than one environment, use `env deploy`, `env reconcile` and `env logs`
instead of `app deploy`, `app reconcile` and `app logs`. The [`piquelctl`
reference](../user/reference/cli.md) covers the other commands, such as secrets,
previews and promotion.

## Clean up

Delete only the example you created. This removes its services and history. If you skipped
staging, omit `--environments production,staging`.

```console
just ctl app delete basic-website --environments production,staging --yes
```

piqueld keeps the environments' named volumes, so deleting an application
doesn't delete its data. Stop the instance with `just dev stop`.

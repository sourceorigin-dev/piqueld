# Deploying your first application

Run nginx on your server and watch piqueld check that it answers an HTTP
request. You can do the whole exercise in the dashboard. This example
doesn't publish a [route](../networking/routes.md), so you can try it without a domain.

## Before you start

- Sign in to the dashboard with [your account](first-account.md). The first
  administrator already has access. If someone invited you, ask for
  [`apps:create`](../accounts/permissions.md#who-may-create-applications)
  and `apps:read`, `apps:write` and `apps:deploy` on the new application.
  Reading its logs needs `logs:read` and removing it needs `apps:delete`.
- Your server needs to pull `nginx:alpine` from Docker Hub.
- Choose a new name if you already have an application called `hello`.
  Use that name throughout, including when you clean up.

## Create and deploy it

Choose **one** method. All three create an application called `hello` with
one service called `web`. Saving a change updates the configuration.
Deploying it starts the container in the `production` environment.

For either terminal method, [sign in to the CLI](first-account.md#sign-piquelctl-in).
Keep `PIQUELD_URL` set for a remote server or use a
[connection profile](../reference/cli.md#connection-profiles). On the host,
you can use `sudo piquelctl` as the [host operator](../accounts/recovery.md#the-host-operator)
without signing in.

### In the dashboard

1. Open **Applications** and select **New application**. Enter `hello` in
   **Application name** and select **Create application**.

   ![The new application form with hello as the name](../../images/getting-started/new-application.png)

2. On the **Services** tab, select **Add service**. Enter `web` in **Service
   name** and `nginx:alpine` in **Container image**. Select **Add service**.

   ![The service form with web and its nginx image](../../images/getting-started/add-service.png)

3. Open **web** → **Rollout**. Select **Show** beside **Health check**.
   Set **Check type** to **HTTP**, **Port** to `80` and **Path** to `/`.
   Select **Save changes**.

   ![The health check that requests the nginx home page on port 80](../../images/getting-started/health-check.png)

4. Select **hello** above the service name to return to the application.
   Select **Preview** and check that the image is `nginx:alpine`.

   ![The deployment preview before starting nginx](../../images/getting-started/deployment-preview.png)

5. In the preview, select **Deploy to production**. The **Deployments**
   tab opens for **production**.
   [Check the result](#check-that-it-works) once the deployment finishes.

### With piquelctl

Run these commands in the same shell.

```console
piquelctl app create hello
piquelctl app service add hello web nginx:alpine
piquelctl app service health http hello web 80 --path /
piquelctl app deploy hello
```

Each command asks you to confirm. The first three each save one change, and
`app deploy` deploys the saved configuration to the application's
`production` environment. It prints each step and
waits until the deployment finishes. In a script, add `--yes` to skip the
confirmations.

### From a manifest

Save this as `hello.toml` on the machine where you run `piquelctl`.

```toml
api_version = "piqueld.dev/v1alpha1"
kind = "Application"

[metadata]
name = "hello"

[[spec.services]]
name = "web"

[spec.services.source]
type = "image"
image = "nginx:alpine"

[spec.services.healthcheck]
type = "http"
port = 80
path = "/"
```

Validate the file. If you see `Manifest is valid for application "hello".`,
apply it and confirm the deployment to `production`.

```console
piquelctl app validate --file hello.toml
piquelctl app apply --file hello.toml --deploy
```

To review the changes first, run `piquelctl app plan --file hello.toml`
before applying the file. To get the [manifest](../reference/manifest.md)
of an application you created another way, run `piquelctl app manifest hello`.

## Check that it works

### In the dashboard

1. Switch to **Overview** in **production**. If you left the page,
   open **Applications** → **hello** and select **production**.
2. Look for **Ready** and check **Observed services**. When `web` has one
   healthy replica, nginx has answered piqueld's request.

   ![The production environment with one of one replicas healthy for web](../../images/getting-started/environment.png)

3. Open **Logs**. Look for requests to `/` from the health check.

### With piquelctl

1. Run `piquelctl app show hello`. Check for `ready` beside `production`.
   The replica count under `Service: web` is the number you asked for.
2. Run `piquelctl app logs hello` and look for requests to `/`.

## Change it

Try running two copies of `web`.

- **In the dashboard**, return to **hello** and open **Services** → **web**.
  On **Image & process**, select **Show** beside **Source & scaling**. Set
  **Replicas** to `2` and select **Save changes**. Go back
  to the application through the **hello** breadcrumb, then select **Deploy to
  production**.
- **With `piquelctl`**, run
  `piquelctl app service replicas hello web 2 --deploy`.
- **From the manifest,** add `replicas = 2` to the existing
  `[[spec.services]]` entry, then run
  `piquelctl app apply --file hello.toml --deploy` again.

Return to production's **Overview** and check for two healthy replicas
under **Observed services**, or run `piquelctl env show hello production`.
To keep the example running with one container, set the count back to `1`
the same way and deploy again.

## Next steps

- Put the website on an HTTPS address with a [route](../networking/routes.md).
- Add a `staging` environment, as in
  [environments and promotion](../applications/environments.md).
- Build images from a Git repository, as in
  [building images from Git](../applications/git-builds.md).

## Remove the example

Keep `hello` if you want to try the next guides. Otherwise, delete only
the application you created for this exercise. This removes its containers and
history, and deletes its previews with their volumes. Its environments' named
volumes are kept, so that their data isn't lost by accident.

Open **Applications** → **hello**, or select **hello** above the environment name.
Open its **Settings** tab, select **Delete application** and confirm.

Or run this on your signed-in machine and confirm.

```console
piquelctl app delete hello
```

If you saved `hello.toml`, you can remove your local copy too.

## Troubleshooting

- **The first attempt timed out.** Open the deployment and check
  **Attempts**. A `convergence_timeout` means the service didn't reach
  the requested replica count in time. If piqueld is retrying, follow
  that attempt. You don't need to start another deployment.
- **`piquelctl` stopped waiting.** Its default wait is 15 minutes. The
  operation continues. Find the deployment's ID in
  `piquelctl env history hello production`. To follow it for another
  30 minutes, run `piquelctl --wait-timeout 30m operation <operation-id>`
  with that ID.
- **The deployment fails.** Open the failed deployment on the
  environment's **Deployments** tab. Follow the [diagnostic](../operations/history.md#find-out-why-something-failed)
  for the failed step.
- **The service never becomes healthy.** Check that the health check's port
  and path match what the container serves, and read its logs.

# Receiving webhooks

This page lets GitHub tell piqueld about each push, through the
[GitHub App](../applications/github.md), so that applications that
[deploy on push](../applications/deploy-on-push.md) with
`sync = { mode = "webhook" }` deploy it right away. GitHub needs a public
address to send these reports to, but piqueld's API and dashboard stay off the
internet. So piqueld receives them on a webhook hostname: a public hostname on
which it accepts the GitHub App's webhooks, and nothing else.

## Before you start

- The gateway serves public routes, on ports 80 and 443 or through a
  [Cloudflare Tunnel](cloudflare.md#serve-public-routes-through-a-cloudflare-tunnel);
  see [Serving an application over HTTPS](routes.md). Or you run
  [your own reverse proxy](#behind-your-own-reverse-proxy).
- A hostname for webhooks alone, such as `hooks.example.com`. Applications
  can't route it or any name below it, so don't pick your website's domain:
  with `hooks.example.com`, `example.com` and its other subdomains stay
  available.
- An application whose manifest lives in a GitHub repository; see
  [repository-backed manifests](../reference/manifest.md#repository-backed-manifests).
- Run `piquelctl` on the host, or on any machine where it is signed in.
- Connecting the GitHub App needs the `settings:manage`
  [permission](../accounts/permissions.md#grants). Turning on deploying on
  push needs `apps:write` and `apps:deploy` on the application. The dashboard
  hides or disables the controls you can't use.

## Set it up

1. Set the webhook hostname, which piqueld applies by restarting. Setting it
   needs `settings:manage`. It turns no public traffic on: the gateway serves the
   hostname while public traffic is on, and otherwise only
   [your own reverse proxy](#behind-your-own-reverse-proxy) does.

   - In the dashboard, open **Settings**, then the **Networking** tab. On
     the **Addresses** card, select **Set webhook hostname**. Enter the
     hostname, select **Check** to see whether piqueld accepts it, then
     select **Save and restart**. The dashboard shows the restart's progress
     and reconnects once piqueld is back.
   - With `piquelctl`, check it first, then set it:

     ```console
     piquelctl addresses set-webhook hooks.example.com --check
     piquelctl addresses set-webhook hooks.example.com
     ```

     The first command saves nothing. The second prints the new webhook URL
     and restarts piqueld.
   - Through the API, send `PUT /api/v1/system/addresses/webhook` with
     `{"hostname": "hooks.example.com"}`, or
     `POST /api/v1/system/addresses/webhook/check` to check it without
     saving it.

   To pin it instead, set it in your configuration, where it replaces the
   stored hostname:

   ```nix
   services.piqueld.settings.ingress.webhook_hostname = "hooks.example.com";
   ```

   Or, in `config.toml`:

   ```toml
   [ingress]
   webhook_hostname = "hooks.example.com"
   ```

2. If you set it in the configuration, rebuild the system, or restart the
   daemon. piqueld reads the setting only when it starts.

3. Create the hostname's DNS records, as for a public route: an A record to
   your server, or a proxied CNAME record to your tunnel. If piqueld
   [manages your DNS records](dns-records.md), it creates them.

   The gateway gets the hostname's certificate like a public route's. Through
   a tunnel, Cloudflare serves its HTTPS.

4. [Connect the GitHub App](../applications/github.md#connect-the-github-app)
   with push delivery, and install it on the application's repository. The
   application's repository must be its `https://github.com/` URL.
   For a [configured app](../applications/github.md#set-an-existing-app-in-the-configuration-file),
   set the webhook URL and secret on GitHub, set `github.app.webhook_secret_file`
   and restart piqueld. For a saved app, run `piquelctl github webhook enable`
   only if push delivery is off or the URL has changed. It sets a new secret.

5. Make the application deploy on push with the webhook:

   - In the dashboard, open the application's **Settings** tab. Under
     **Repository manifest**, select **Edit repository**. Set **Deploy on push** to **GitHub App webhook**,
     then select **Save changes**.
   - With `piquelctl`, use
     [`app repository sync`](../reference/cli-commands.md#piquelctl-app-repository-sync):

     ```console
     piquelctl app repository sync notes webhook
     ```

   - In the manifest you apply with `piquelctl app apply`, set `sync` in
     `[spec.manifest]`. piqueld ignores it in the file it fetches from the
     repository.

     ```toml
     [spec.manifest]
     sync = { mode = "webhook" }
     ```

6. Opt the `production` environment in. Pushes deploy only the environments
   that opt in, and `production` doesn't by default:

   - In the dashboard, open the environment's **Settings** tab. In its
     **Source** card, select **Deploy on push**. Its **Deploy on push** label
     then says `Following`.
   - With `piquelctl`, use
     [`env sync`](../reference/cli-commands.md#piquelctl-env-sync):

     ```console
     piquelctl env sync notes production on
     ```

   - In the manifest, set `sync` in the environment's
     [declaration](../reference/manifest.md#declared-environments):

     ```toml
     [spec.environments.production]
     sync = true
     ```

   An environment that was never deployed starts following pushes from its
   first deployment. Until then, the label says `Waiting for a deployment`.

The [deploying on push](../reference/manifest.md#deploying-on-push) reference
describes the application's side.

## Change or remove the webhook hostname

Changing or removing the hostname needs `settings:manage`, and restarts
piqueld. It changes nothing on GitHub: a connected GitHub App keeps sending
pushes to its previous webhook URL until you point it at the new one.

- In the dashboard, on the **Addresses** card, select **Change** or
  **Remove** next to the **Webhook URL**.
- With `piquelctl`, run `piquelctl addresses set-webhook` with the new
  hostname, or remove it:

  ```console
  piquelctl addresses remove-webhook
  ```

- Through the API, send `PUT` or `DELETE` to
  `/api/v1/system/addresses/webhook`.

The answer says what the connected GitHub App needs, in its `github_app`
field through the API:

- **`configured_webhook`** means the [configuration file sets the app](../applications/github.md#set-an-existing-app-in-the-configuration-file).
  Update the webhook URL on GitHub and match its secret to
  `github.app.webhook_secret_file`. If you removed the hostname, clear
  **Active** on GitHub and remove the secret setting. Restart piqueld
  after changing the file.
- **`update_webhook_url`**: the app reports pushes. After a change, once
  piqueld restarted, select **Update webhook** on the **GitHub** card, or run
  `piquelctl github webhook enable`, which points the
  app's webhook at the new URL, such as
  `https://hooks2.example.com/hooks/github`, keeping the app. After removing
  the hostname, select **Turn off push delivery** there, or run
  `piquelctl github webhook disable`, and turn the webhook
  off in the app's settings on GitHub. Until then, GitHub's deliveries fail,
  and applications that deploy on push stop following pushes.
- **`enable_webhook`**: the app gives repository access only. Once piqueld
  restarted, [turn its push delivery on](../applications/github.md#turn-push-delivery-on-or-off)
  to receive its pushes.
- **`none`**: nothing to do on GitHub: no app is connected, nothing changed,
  or the removed hostname's app was created without a webhook.

While the configuration file sets `ingress.webhook_hostname`, the dashboard
shows **(set by the configuration file)** and offers no changes. Change it
there instead.

## Check that it works

The **Addresses** card, on the **Networking** tab of **Settings**, shows
the **Webhook URL** and what delivers it. Or show it with `piquelctl`:

```console
$ piquelctl addresses status
Dashboard: https://piqueld.example.com
MCP endpoint: https://piqueld.example.com/api/v1/mcp
Public MCP endpoint: none
Webhook URL: https://hooks.example.com/hooks/github
Webhook delivery: The gateway serves it on ports 80 and 443: its DNS record must point at this server.
```

**Webhook delivery** says how deliveries reach piqueld now: through the
gateway on ports 80 and 443, through the Cloudflare Tunnel, or, while public
traffic is off, only through your own reverse proxy. It doesn't prove that
they arrive: the **Webhook hostname**
[installation check](../reference/cli.md#installation-checks) is `ready`
only once piqueld accepted one, `degraded` when GitHub's latest delivery
didn't reach piqueld, and `pending` until then.

`piquelctl github show` says whether piqueld accepted a delivery since it
started, and `piquelctl github check` says where the app's webhook delivers
and how GitHub's latest delivery went:

```console
$ piquelctl github check
Repository access: example: selected repositories
Webhook: https://hooks.example.com/hooks/github, which is piqueld's
Latest delivery: push at 2026-12-10T09:42:13Z: 204 OK
```

On GitHub, the app's settings also list its
[recent deliveries](https://docs.github.com/en/apps/maintaining-github-apps/troubleshooting-github-app-webhooks)
under **Advanced**. Each push to a repository the app is installed on adds a
`push` delivery, answered with `204`.

From any machine, a request for anything else on the hostname gets a 404:

```console
$ curl -s -o /dev/null -w '%{http_code}\n' https://hooks.example.com/
404
```

## What piqueld accepts

piqueld only accepts `POST` requests to
`https://hooks.example.com/hooks/github`, signed with the GitHub App's webhook
secret, the way GitHub signs them in its `X-Hub-Signature-256` header:

| Response | When |
| --- | --- |
| 204 | The delivery is signed with the app's secret. |
| 401 | It isn't signed, the signature is wrong, or no app that receives pushes is connected. |
| 404 | Any other path. |
| 405 | Another method than `POST`, on the webhook path. |
| 408 | The request took more than 10 seconds. |
| 413 | Its body is over 1 MiB. |
| 503 | piqueld can't read the app's secret, or 16 deliveries are already being handled. |

Plain HTTP requests are redirected to HTTPS. Through a tunnel, Cloudflare
redirects them once **Always Use HTTPS** is on.

A signed `push` makes piqueld check the branches of the repository it names
soon, for every application whose manifest repository is that one's
`https://github.com/<owner>/<repository>` URL, at most once every 30 seconds
for each repository. Other events change nothing. piqueld reads only the
repository's name from a delivery: it lists the branches itself, so a
delivery can't choose what gets deployed.

For a saved app, piqueld encrypts the webhook secret with the
[secret master key](../reference/configuration.md#secret-storage). Lost-key
recovery deletes the saved credentials. A configured app reads its secret
from `github.app.webhook_secret_file` and stays active after recovery.

Refused deliveries aren't recorded in the audit trail. A wrong signature is
logged as `webhook delivery refused: its signature does not verify`.

## Behind your own reverse proxy

piqueld serves webhooks whenever it has a webhook hostname, set in the
configuration or stored, even with public traffic, `ingress.public`, off. It listens on a Unix socket in its data directory,
`/var/lib/piqueld/ingress/control/webhooks.sock` by default. Without the
gateway, another reverse proxy can forward to it:

- It serves HTTPS for the webhook hostname.
- It forwards only the path `/hooks/github` to the socket.
- It runs as the daemon's user, `piqueld`, the only one that can open the
  socket.
- It refuses request bodies over 1 MiB, like the gateway.
- It passes on the request's `Host` header. Without it, after you correct the
  app's webhook URL on GitHub, the **Webhook hostname** check may stay
  `pending` until one more push.

Without the gateway, piqueld doesn't
manage the hostname's DNS records or certificate: you create the records, and
your proxy gets the certificate.

## Troubleshooting

- **`piquelctl github show` says pushes are `Off`.** The app gives
  repository access only. Set the hostname, as in [Set it up](#set-it-up),
  then [turn its push delivery on](../applications/github.md#turn-push-delivery-on-or-off).
- **GitHub reports `204`, but nothing deploys.** The application's
  repository URL isn't the repository's `https://github.com/` URL, such as an
  SSH URL, or its **Deploy on push** isn't **GitHub App webhook**, or the
  environment isn't opted in. See
  [deploying on push](../applications/deploy-on-push.md#troubleshooting).
- **GitHub reports `401`.** The app connected to piqueld isn't the one
  sending the delivery, such as an app you disconnected but didn't delete on
  GitHub, or push delivery is off in piqueld. Check the sending app. For a
  configured app, match the webhook secret to `github.app.webhook_secret_file`
  and restart piqueld if the file changed. For a saved app,
  `piquelctl github webhook enable` gives the webhook a new secret.
- **GitHub reports `503`.** Check the daemon logs: piqueld can't decrypt the
  secret, for example after its secret key changed.
- **A route for the webhook hostname, or a name below it, is refused with
  `hostname_conflict`.** piqueld keeps it for webhooks.
- **Setting the hostname is refused with `hostname_conflict`.** It is your
  website's, the MCP endpoint's or the dashboard's hostname, or an
  application's route uses it, a name below it, or a wildcard covering it.
  Use a different hostname, or remove that route and deploy first. Nothing is
  saved and piqueld doesn't restart.
- **Setting the hostname is refused with `integration_pinned`.** The
  configuration file sets `ingress.webhook_hostname`. Change it there
  instead.
- **The daemon's log says `the stored hostname is not served`, with
  `setting=ingress.webhook_hostname`.** The configuration file, or another of
  piqueld's hostnames, now uses that hostname for something else. Set another
  one, or remove it with `piquelctl addresses remove-webhook`.
- **The daemon doesn't start, with `ingress.private.dashboard_hostname must
  differ from ingress.webhook_hostname`.** Use two different hostnames.

# Publishing piqueld.dev

To check the site running today, use the
[publication instructions on Nightly](https://docs.piqueld.dev/nightly/dev/publishing.html)
or open `docs/dev/publishing.md` at the deployed commit. The stable book
describes the site at release time.

piqueld.dev is served by a piqueld instance, as two applications:

- `piqueld-dev` serves the marketing site at <https://piqueld.dev> and this
  book at <https://docs.piqueld.dev>. Each [preview](#preview-a-branch)
  serves a branch's site and its book under `/nightly/` on the tailnet.
- `piqueld-observability` receives the instance's own telemetry, and shows it
  in Grafana at `grafana.piqueld.dev`, on the instance's tailnet.

Every push to `main` deploys both. This page sets them up once, on the
instance that serves them, then shows how to preview a change.

Follow each deployment from the manifest at the deployed commit.
[`deploy/piqueld-dev.toml`](https://github.com/sourceorigin-dev/piqueld/blob/main/deploy/piqueld-dev.toml)
builds the site from `apps/site` and the book through `deploy/docs`.
[`deploy/piqueld-observability.toml`](https://github.com/sourceorigin-dev/piqueld/blob/main/deploy/piqueld-observability.toml)
uses the collector and dashboards in `deploy/observability`.

The telemetry stack is an application of its own because
[previews are never granted telemetry](../user/operations/telemetry.md#receive-telemetry-in-an-application):
in a preview of one application with both, the collector couldn't start. The
user guide's
[observability stack](../user/operations/observability-stack.md) is
a smaller version of this stack, for any instance.

To add another site, add its service, route and hostname variables to
`deploy/piqueld-dev.toml` in a pull request.

## Check the published editions

Open [the book](https://docs.piqueld.dev/) and compare the version at the
top with `version.number` in the
[stable feed](releasing.md#channels), `stable.json`.
The first site build after the channel moves publishes the new default.
A channel update alone doesn't deploy the site. If the release is newer
than the site, check the next deployment of `main`.

Each release on the stable channel has its own address, such as
`/v0.2.0/`. The build reads the release history from `stable-notes.json`
alongside the feed and checks each tag against its recorded commit.
Each edition has its own search index, screenshots and schemas. Links to
examples and schemas point to that release's commit.

The book at [Nightly](https://docs.piqueld.dev/nightly/) follows the
deployed commit of `main`. It can run ahead of the latest nightly binary.

To check the build locally on Linux, run these commands at the repository
root. They read both channel files from one revision and use local release
tags for the books.

```console
git fetch origin refs/heads/channels:refs/remotes/origin/channels 'refs/tags/v*:refs/tags/v*'
mkdir -p target/channels
git archive origin/channels stable.json stable-notes.json | tar -x -C target/channels
nix develop .#docs --command bash deploy/docs/build.sh target/channels "$PWD"
```

Check the version in `target/editions/index.html` and the links to the
numbered editions and nightly. If a tag disagrees with the channel, the
build stops. Compare the tag's commit with the corresponding entry in
`stable-notes.json` before retrying.

In `target/editions`, check that `robots.txt` points to `sitemap.xml`.
The sitemap lists stable and nightly chapters, leaving out the numbered
archives. Each edition's `llms.txt` links to its own Markdown chapters.
mdBook expands included files and publishes each chapter alongside its
HTML page. The page links to the Markdown with `rel="alternate"`.

After publishing, check that the [site index](https://piqueld.dev/llms.txt)
points to the Nightly ChatGPT guide and that the guide returns
`Content-Type: text/markdown`.

```console
curl -fsSI https://docs.piqueld.dev/nightly/user/accounts/chatgpt.md
```

## Check ChatGPT access

Check search and direct requests separately. The [OpenAI crawler
guide](https://developers.openai.com/api/docs/bots) lists the IP ranges for
each. The two public sites allow `OAI-SearchBot` and `ChatGPT-User` in
`robots.txt`. Direct requests may ignore this file. The settings for the
training crawler, `GPTBot`, are independent.

1. Fetch `/robots.txt` and `/llms.txt` on both hosts. Check the responses
   served through Cloudflare, which can add its own directives. Open the
   [Nightly guide](https://docs.piqueld.dev/nightly/user/accounts/chatgpt.md)
   and check that it returns Markdown.
2. Ask ChatGPT to open that exact URL and name the first tool the guide
   suggests. Fetch the same URL with `curl` for comparison. Record both
   times in UTC. Separately, search for the guide with
   `site:docs.piqueld.dev`. A successful fetch doesn't guarantee indexing.
3. In [Cloudflare Security Analytics](https://developers.cloudflare.com/security/analytics/),
   open **Traffic**. Pick a time range that covers both requests. Select
   **Add filter** and choose the host or path. If the field is missing,
   look under **Top statistics** for the hostname or path and select
   **Filter** next to it. You can also expand rows in **Sampled logs**
   and check **Request details**. Compare the user agent and response
   code with the `curl` request. Sampling can leave out either request.
4. In [AI Crawl Control](https://developers.cloudflare.com/ai-crawl-control/features/analyze-ai-traffic/),
   compare **All requests** with **Allowed requests** for `ChatGPT-User`
   and `OAI-SearchBot` separately. Zero requests means Cloudflare reported
   no matching traffic. Verify crawler identity against the published IP
   ranges before attributing a request to OpenAI.
5. For a block or challenge, look up the Ray ID from the `cf-ray`
   response header in **Events**. Check which service took action.
   [Error 1010](https://developers.cloudflare.com/support/troubleshooting/http-status-codes/cloudflare-1xxx-errors/error-1010/)
   means Cloudflare refused that client's browser signature. Another
   client can get a different response for the same URL.
   Check the [Search and Agents policies](https://developers.cloudflare.com/bots/additional-configurations/block-ai-bots/)
   separately from Training. If the request reached the origin, compare
   its status with the response at the edge.

## Before you start

These steps set up an instance that doesn't serve piqueld.dev yet. If the
instance already serves it, such as from other applications, migrate that
deployment to these two applications instead: these steps would create new
ones, which can't deploy while the others hold their hostnames.

- The instance serves public routes through
  [HTTP ingress](../user/networking/routes.md), and has a
  [webhook hostname](../user/networking/webhooks.md) whose DNS is public, so
  GitHub can report pushes. It also serves
  [private routes](../user/networking/private-routes.md) on its tailnet, with
  a [DNS-01 provider](../user/networking/wildcards.md#dns-01-certificates) for
  `piqueld.dev`.
- The host is `x86_64-linux`, the only Linux system the flake's `docs` shell
  supports, and can reach GitHub and `cache.nixos.org` while it builds.
- You can create applications on the instance, change and deploy them, and
  run commands in them: `apps:create`, `apps:write`, `apps:deploy` and
  `apps:exec`. Granting `piqueld-observability` the daemon's telemetry also
  needs `telemetry:grant`, which only `admin` holds by default; see
  [permissions](../user/accounts/permissions.md#grants).
- You can change the DNS of `piqueld.dev` and the settings of the
  `sourceorigin-dev/piqueld` repository on GitHub.

Run the `piquelctl` commands on this page from a checkout of `main`, on the
host or on any machine where `piquelctl` is signed in to the instance.

## Set it up

1. Point the hostnames at the instance:
   - `piqueld.dev`, `www.piqueld.dev` and `docs.piqueld.dev`, like any public
     route: an `A` record to the host's public address, a CNAME to the tunnel
     (flattened at the zone's apex) with a
     [Cloudflare Tunnel](../user/networking/cloudflare.md#serve-public-routes-through-a-cloudflare-tunnel),
     or nothing when piqueld
     [manages the zone's records](../user/networking/dns-records.md).
   - `grafana.piqueld.dev` and `*.preview.piqueld.dev`, like any
     [private route](../user/networking/private-routes.md#dns-for-private-routes):
     `A` and `AAAA` records to the apps node's tailnet addresses, or nothing
     when piqueld manages the zone's records. The wildcard covers every
     preview's hostnames.

2. Check what saving the manifests would do:

   ```console
   piquelctl app plan --file deploy/piqueld-dev.toml
   piquelctl app plan --file deploy/piqueld-observability.toml
   ```

   The first plan creates the `piqueld-dev` application, with its `site` and
   `docs` services, its routes on `piqueld.dev` and `docs.piqueld.dev`, and
   the redirect from `www.piqueld.dev`. The second creates
   `piqueld-observability`, with its `collector`, `prometheus`, `tempo`,
   `loki` and `grafana` services, and its route on `grafana.piqueld.dev`.

3. Save the websites' manifest and deploy it:

   ```console
   piquelctl app apply --file deploy/piqueld-dev.toml
   piquelctl app deploy piqueld-dev
   ```

   `app apply` and `app deploy` ask you to confirm. `app deploy` then waits
   until the deployment finishes. The first build downloads the Nix image and
   the documentation toolchain, and can take several minutes. Later builds
   reuse them, and only rebuild the book.

4. Save the telemetry stack's manifest, grant its environment the daemon's
   telemetry, and deploy it:

   ```console
   piquelctl app apply --file deploy/piqueld-observability.toml
   piquelctl env telemetry piqueld-observability production on
   piquelctl app deploy piqueld-observability
   ```

   Grant the telemetry first: without it, the collector can't start, and the
   deployment fails.

5. [Connect the GitHub App](../user/applications/github.md#connect-the-github-app)
   on the dashboard's **Settings** page, in the `sourceorigin-dev`
   organization, and install it on the `piqueld` repository. Its pushes then
   reach both applications, which read that repository.

From now on, change the sites and the stack through pull requests to `main`,
including their manifests: each push to `main` deploys the manifests, the
book and the stack's configuration of that commit. Services whose
configuration didn't change keep running. Applying a file again is safe,
since it is the same manifest the repository holds.
[Repository-backed manifests](../user/reference/manifest.md#repository-backed-manifests)
and [deploying on push](../user/reference/manifest.md#deploying-on-push)
describe how this works.

## Check that it works

The site serves the marketing pages and the book:

```console
curl --fail --head https://piqueld.dev/
curl --fail --head https://docs.piqueld.dev/
curl --fail --head https://docs.piqueld.dev/nightly/dev/publishing.html
curl --fail https://piqueld.dev/sitemap.xml
curl --fail https://docs.piqueld.dev/sitemap.xml
curl --fail https://piqueld.dev/llms.txt
curl --fail https://docs.piqueld.dev/llms.txt
```

`piquelctl status` shows the telemetry receiver connected. Open
<https://grafana.piqueld.dev> from the tailnet, and sign in as `admin` with the
generated password:

```console
piquelctl app exec piqueld-observability grafana -- cat /run/secrets/grafana-admin-password
```

Grafana sets it when it first starts, so regenerating the secret doesn't
change it; change it in Grafana instead. Grafana's **piqueld** folder holds the
dashboards.

After the next push to `main`, check that both deployed:

```console
piquelctl env show piqueld-dev production
piquelctl env show piqueld-observability production
```

Each `Sync` line says `following`, with the commit of that push. In GitHub,
each webhook's **Recent Deliveries** shows each push, with piqueld's response
`204`.

## Preview a branch

A [preview](../user/reference/manifest.md#previews) of `piqueld-dev`
serves a branch's site and book, so you can read a change before it reaches
`main`. Its routes are private, on the tailnet. With the slug piqueld gives
the preview, such as `piqueld-dev-feat-x-3fa2c1`, the site is on
`https://<slug>.preview.piqueld.dev` and the book on
`https://docs-<slug>.preview.piqueld.dev/nightly/`.

To preview your worktree without pushing it, uncommitted changes included,
run this from the worktree:

```console
piquelctl preview deploy piqueld-dev --local
```

It deploys to the preview of the current branch, creating it if needed. Add
`--slot <name>` to give each agent working on one branch a preview of its
own. To preview a pushed branch instead, run
`piquelctl preview create piqueld-dev --branch <branch>`, or select
**New preview** on the application's **Overview** tab in the dashboard.

Then list the preview's URLs:

```console
piquelctl preview show piqueld-dev <branch>
```

For a preview with a slot, add `--slot <name>` here and when you delete it.

Append `/nightly/` to the preview's docs URL to see your changes. The
root of that URL serves stable. The preview's site still links to the book
on `docs.piqueld.dev` because its links are absolute.

Delete the preview when you are done:

```console
piquelctl preview delete piqueld-dev <branch>
```

The [`piquelctl` reference](../user/reference/cli-commands.md#piquelctl-preview)
covers the other preview commands, such as pruning the previews of deleted
branches.

## Send applications' telemetry to it

Other applications on the instance can send their own telemetry to the
collector. Uncomment the `[[spec.exports]]` of
`deploy/piqueld-observability.toml`, with their names in place of `my-app`.
Then import the collector in each of them, and point its OpenTelemetry SDK at
it:

```toml
[[spec.imports]]
application = "piqueld-observability"
service = "collector"

[[spec.services]]
name = "web"
[spec.services.environment]
OTEL_EXPORTER_OTLP_ENDPOINT = "http://collector.piqueld-observability:4317"
OTEL_EXPORTER_OTLP_PROTOCOL = "grpc"
```

## Build the images locally

From the root of the repository:

```console
docker build --file deploy/docs/Dockerfile --tag piqueld-docs .
docker run --rm --publish 8080:8080 piqueld-docs
```

Open <http://localhost:8080/nightly/> for your checkout and
<http://localhost:8080/> for stable. The marketing site builds the same
way from `deploy/site/Dockerfile`; to look at it without Docker, see
[`apps/site`](https://github.com/sourceorigin-dev/piqueld/tree/main/apps/site). To build it in a
[development instance](development.md#docker)'s engine rather than the host's,
pass `-H unix://<that engine's socket>` to each `docker` command.

## Troubleshooting

- **The deployment fails with `git_build_failed`.** The build's output ends
  with the error. List the builds with
  `piquelctl build list --app piqueld-dev`, then read one with
  `piquelctl build logs <number>`. Both sites deploy together. A fresh
  docs build needs the `channels` branch and each release tag in the
  stable history. If fetching or verifying one fails, even a marketing
  site change waits. [Check the editions](#check-the-published-editions)
  and retry once the inputs are available and agree.
- **The first deployment fails with `preparation_timeout`.** The build took
  longer than
  [`reconciliation.prepare_timeout_seconds`](../user/reference/daemon-settings.md#reconciliationprepare_timeout_seconds),
  300 seconds by default. Deploy again with
  `piquelctl app deploy piqueld-dev`: the steps that finished
  stay cached. If it keeps failing, raise the setting.
- **The deployment fails with `hostname_conflict`.** Another application
  holds `piqueld.dev`, `www.piqueld.dev`, `docs.piqueld.dev` or
  `grafana.piqueld.dev`. This instance already serves piqueld.dev: migrate
  that deployment instead.
- **A preview's URLs don't open.** Check that the device you open them from
  is on the tailnet, and that `*.preview.piqueld.dev` resolves to the apps
  node's tailnet addresses. The first preview's certificate,
  `*.preview.piqueld.dev`, can take up to 10 minutes to issue.
- **A push deploys nothing.** `piquelctl env show <application> production`
  says why on its `Sync` line, and GitHub's **Recent Deliveries** shows whether
  the delivery failed. A `401` means the secret doesn't match: generate a new
  one and copy it into GitHub again.

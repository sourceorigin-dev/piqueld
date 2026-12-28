# Introduction

Imagine a blog with a web server and a database. You want to try a new
version of the web server without changing what visitors see. Here's how
piqueld handles that on a single Linux server running Docker Swarm.

1. **Save** the blog's configuration. Both services belong to one
   [application](applications/services.md). You can edit it in the
   [dashboard](dashboard.md), with [piquelctl](reference/cli.md) or in
   a [manifest](reference/manifest.md). Visitors still see the old version.
2. **Deploy** to [staging](applications/environments.md). piqueld pulls
   or builds the images and checks that the services start. Check the
   staging site yourself before you send visitors there.
3. **Promote** the tested [release](applications/environments.md#promote-releases)
   to production. The images stay the same. Production keeps its own data
   and can use a different hostname and secrets.

A single environment is enough for your [first deployment](getting-started/first-app.md).
You can add staging later. For automation, the dashboard and CLI use the
same [HTTP API](reference/api.md) you can call directly.

## Concepts

- **Application**: a set of services that work together, such as a website
  and its database.
- **Manifest**: the TOML file that describes an application. You can apply a
  manifest file, or edit its settings in the dashboard or with `piquelctl`:
  either way, you change the application's saved manifest.
- **Service**: one container image, run as one or more replicas. Its image is
  pulled from a registry, or built from a Git repository.
- **Environment**: a running copy of an application, with its own
  deployments, secrets, volumes and routes. By default, an application starts
  with a `production` environment, and you can add others, such as `staging`.
- **Deployment**: one version of an application, deployed to an environment.
  Saving a change never touches what's running; deploying does. See its steps in
  [deployment history](operations/history.md).
- **Release**: what a deployment ran, down to the exact images. You can
  promote a release to another environment, which then runs the same images
  without building them again.
- **Preview**: a short-lived environment for a Git branch or your local
  changes, which you delete when you're done.
- **Route**: an HTTPS address that sends requests to a service, or redirects
  them, either public or only reachable on your tailnet, your private Tailscale network.
- **Link**: a private connection that lets one application's service reach a
  service of another application. Both applications have to agree to it.

## Limits

- piqueld manages a single host. It doesn't run clusters of several machines.
- Routes serve applications over HTTPS, and redirect plain HTTP to it.
  piqueld doesn't publish other TCP or UDP ports, though an application's
  services reach each other on any port.
- It doesn't manage registry credentials.

## Get started

1. [Install piqueld](getting-started/install.md).
2. [Create your account](getting-started/first-account.md).
3. [Deploy your first application](getting-started/first-app.md).

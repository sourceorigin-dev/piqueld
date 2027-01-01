# Summary

[piqueld](README.md)

# Getting started

- [How piqueld works](user/introduction.md)
- [Install piqueld](user/getting-started/install.md)
  - [Check SELinux access](user/getting-started/selinux.md)
- [Create your account](user/getting-started/first-account.md)
- [Deploy your first application](user/getting-started/first-app.md)
- [Dashboard](user/dashboard.md)

# Applications

- [Plan an application](user/applications/README.md)
- [Configure services](user/applications/services.md)
- [Secrets and variables](user/applications/secrets-and-variables.md)
- [Volumes and files](user/applications/volumes-and-files.md)
- [Run jobs before a rollout](user/applications/jobs.md)
- [Connect applications](user/applications/links.md)
- [Run a command in a container](user/applications/commands.md)
- [Connect GitHub](user/applications/github.md)
- [Build an image from Git](user/applications/git-builds.md)
  - [Build on another machine](user/applications/build-machine.md)
- [Deploy on push](user/applications/deploy-on-push.md)
- [Promote from staging](user/applications/environments.md)
- [Restore a deployment](user/applications/restore.md)
- [Preview a change](user/applications/previews.md)

# Accounts and access

- [Manage accounts](user/accounts/accounts.md)
- [Permissions](user/accounts/permissions.md)
- [CLI sign-in and API tokens](user/accounts/cli-and-tokens.md)
- [Agents](user/accounts/agents.md)
- [Connect ChatGPT](user/accounts/chatgpt.md)
- [Monitor build failures](user/accounts/monitoring.md)
- [Recover access](user/accounts/recovery.md)

# Networking

- [Connect Tailscale](user/networking/tailscale.md)
- [Move the dashboard](user/networking/moving-the-dashboard.md)
- [Serve an application over HTTPS](user/networking/routes.md)
- [Private routes on your tailnet](user/networking/private-routes.md)
- [Wildcard routes and DNS-01 certificates](user/networking/wildcards.md)
- [Manage DNS records](user/networking/dns-records.md)
- [Cloudflare](user/networking/cloudflare.md)
- [OVH](user/networking/ovh.md)
- [Receive webhooks](user/networking/webhooks.md)
- [Connect MCP clients to piqueld](user/networking/mcp.md)

# Operations

- [Diagnose a failed deployment](user/operations/history.md)
- [Audit trail](user/operations/audit.md)
- [Notifications](user/operations/notifications.md)
- [Inspect traffic](user/operations/traffic.md)
- [Export telemetry](user/operations/telemetry.md)
- [Deploy an observability stack](user/operations/observability-stack.md)
- [Change daemon settings](user/operations/settings.md)
- [Update piqueld](user/operations/updates.md)
- [Register with the push relay](user/operations/push-relay.md)
- [Backups and upgrades](user/operations/backups.md)

# Reference

- [Application manifest](user/reference/manifest.md)
- [Manifest settings](user/reference/manifest-settings.md)
- [Daemon configuration](user/reference/configuration.md)
- [Configuration file settings](user/reference/configuration-settings.md)
- [Daemon settings](user/reference/daemon-settings.md)
- [NixOS module](user/reference/nixos.md)
- [piquelctl](user/reference/cli.md)
- [piquelctl commands](user/reference/cli-commands.md)
- [HTTP API](user/reference/api.md)
- [Documentation versions](user/reference/versions.md)

# Contributing

- [Set up your toolchain](dev/getting-started.md)
- [Deploy in a worktree](dev/quickstart.md)
- [Run an isolated instance](dev/development.md)
- [Check affected surfaces](dev/surfaces.md)
- [Choose a test suite](dev/contract-coverage.md)
- [Check your change](dev/validation.md)
- [Work on TypeScript packages](dev/typescript.md)
- [Build the mobile app](dev/mobile.md)
- [Check iPhone workflow coverage](dev/mobile-workflows.md)
- [Edit the book](dev/documentation.md)

# Architecture

- [Module boundaries](dev/architecture/dependency-flow.md)
- [Resource planning](dev/architecture/resource-planning.md)
- [Persistence](dev/architecture/persistence.md)
- [Docker reconciliation](dev/architecture/docker-reconciliation.md)
- [Ingress](dev/architecture/ingress.md)
- [Observability](dev/architecture/observability.md)
- [Authentication](dev/architecture/authentication.md)
- [Authorization](dev/architecture/authorization.md)
- [Agents and MCP](dev/architecture/agents.md)
- [Push relay](dev/architecture/push-relay.md)
- [Dashboard](dev/architecture/dashboard.md)

# Design decisions

- [ADR 0001: SQLx SQLite persistence](dev/architecture/adr/0001-sqlx-sqlite.md)
- [ADR 0002: Cargo builds the dashboard](dev/architecture/adr/0002-cargo-built-dashboard.md)
- [ADR 0003: Stored integrations](dev/architecture/adr/0003-stored-integrations.md)
- [ADR 0004: A plain TypeScript client](dev/architecture/adr/0004-plain-typescript-client.md)

# Maintaining piqueld

- [Release a version](dev/releasing.md)
- [Publish the site and book](dev/publishing.md)

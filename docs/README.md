# piqueld

Run your applications on one Linux server. Start with a container image,
check that it answers requests, then decide who can reach it. You can do all
three in the dashboard.

## Deploy your first application

1. [Install piqueld](user/getting-started/install.md) on a server with its
   own Docker Engine. If someone invited you, open their link and register
   a passkey instead. Ask for [permission to create and deploy an application](user/accounts/permissions.md#who-may-create-applications).
2. [Create the first administrator](user/getting-started/first-account.md)
   with a passkey. Already signed in? Go straight to the next step.
3. [Run nginx](user/getting-started/first-app.md) and watch its health
   check pass. You don't need a domain or a public port.

![The dashboard after a first deployment, with a healthy application and the result under Recent deployments](images/getting-started/overview.png)

## Ship a change

- [Build from Git](user/applications/git-builds.md) or
  [follow a branch](user/applications/deploy-on-push.md) automatically.
- [Try a change in a preview](user/applications/previews.md) and
  [promote a tested release](user/applications/environments.md#promote-staging-to-production).
- [Serve a public address](user/networking/routes.md) or
  [keep it on your tailnet](user/networking/private-routes.md).

## When something goes wrong

| What happened | Where to start |
| --- | --- |
| A push did nothing | [Check what the environment follows](user/applications/deploy-on-push.md#troubleshooting) |
| The deployment failed | [Read the diagnostic](user/operations/history.md#find-out-why-something-failed) |
| The new version is broken | [Restore a working deployment](user/applications/restore.md) |
| You lost your passkey | [Recover access](user/accounts/recovery.md) |
| The server needs rebuilding | [Recover piqueld's state](user/operations/backups.md) |

## Look up a detail

Find a [manifest field](user/reference/manifest-settings.md), a
[daemon setting](user/reference/daemon-settings.md), a
[configuration file option](user/reference/configuration-settings.md), a
[command](user/reference/cli-commands.md) or an [API response](user/reference/api.md).

Working on piqueld itself? [Set up a development instance](dev/quickstart.md).

## Contact

- Questions and feedback: [contact@piqueld.dev](mailto:contact@piqueld.dev)
- Security vulnerabilities: [security@piqueld.dev](mailto:security@piqueld.dev).
  Report them privately, never in a public issue; see the
  [security policy](https://github.com/sourceorigin-dev/piqueld/blob/main/SECURITY.md).

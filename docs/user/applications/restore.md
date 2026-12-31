# Restoring a deployment

Return an environment to a deployment it ran before, exactly as it ran, such
as when a new version misbehaves. piqueld deploys it again with the same
manifest, images and secrets, without building anything. It can also do this
on its own when a rollout fails.

## Before you start

- The environment has an earlier deployment that succeeded. This page uses
  `hello`, from
  [deploying your first application](../getting-started/first-app.md), once
  you deployed it again after [changing it](../getting-started/first-app.md#change-it).
- Restoring an environment's deployment needs `apps:deploy` on the
  application, and a preview's `previews:deploy`. Choosing whether an
  environment rolls back on its own needs `apps:write`; see
  [permissions](../accounts/permissions.md#grants).
- For the terminal examples only, use a machine where you've
  [signed in to piquelctl](../getting-started/first-account.md#sign-piquelctl-in).
  For a remote server, keep `PIQUELD_URL` set in this shell or use a
  [connection profile](../reference/cli.md#connection-profiles).

## Restore a deployment

> **Check the data first.** A restore reuses the old images and secret
> versions. It skips jobs and leaves volumes and database migrations as
> they are. Check that the old application can read today's data and that
> its credentials still work.

Restoring keeps the last synced commit. If the branch still points to
that commit, piqueld won't redeploy it just because you restored. A pending
or new push can replace the restored version.

If the environment [follows a branch](deploy-on-push.md#deploy-every-push),
select **Stop deploying on push** under **Settings** → **Source** first.
If the manifest
controls the source, pause automatic deployments for the application under
**Settings** → **Edit repository**. Set **Deploy on push** to **Off** and
select **Save changes**. This affects every environment and preview.
Correct the source before turning automatic deployments back on.

### In the dashboard

1. Open the environment, such as **production** on `hello`'s **Overview**
   tab, then its **Deployments** tab. It lists the environment's deployments,
   newest first.
2. Select the deployment to return to, to open its page. Each deployment that
   succeeded offers **Restore** at the top of its page, except the newest one
   when the environment runs it. So after a deployment failed, you can restore
   the one before it.

   ![The page of hello's first production deployment: a Restore button beside its title, then its origin, revision, release and operation ID, and its progress](../../images/applications/restore.png)

3. Check the environment, release and deployment time. Select **Restore**
   and confirm.

The restore is a new deployment, and the dashboard opens its page. It reads
"Restored from deployment" and the ID of the one it restored, and comes first
on the **Deployments** tab.

### With piquelctl

1. List the environment's deployments, newest first:

   ```console
   $ piquelctl env history hello production
   operation-01a16da0f1c87a5e9b9d2b53a4f35b11  succeeded  created 2026-10-24 11:28:25Z  (current, last successful)
     Origin: built from its source
     Release: rel-01a16da0f4e17c2c84b4b8b6c1a5b8d2
   operation-01a16d9f8e3b7e6aa1f27c46d0b9a3c4  succeeded  created 2026-10-24 11:26:53Z
     Origin: built from its source
     Release: rel-01a16d9f90cf73f1b2a1e5d43e2c7f19
   ```

   Each line has the deployment's ID, its outcome, and when it was created,
   in UTC. `current` marks the one the environment runs. The
   command lists three deployments at a time, up to 100 with `--limit`, and
   prints a cursor to pass with `--cursor` for older ones.

2. Restore the earlier one:

   ```console
   piquelctl env restore hello production operation-01a16d9f8e3b7e6aa1f27c46d0b9a3c4
   ```

   After you confirm, the command waits until the deployment finishes. Add
   `--no-wait` to return once piqueld accepts it.

For a [preview](previews.md), check **Deploy on push** on its **Overview**
before restoring. A pending push can replace the restored version. To pause
pushes, turn them off for the whole application as above. A preview can't
opt out on its own.

Use the preview's **Deployments** tab in the dashboard,
or `piquelctl preview history` and `piquelctl preview restore`, which name the
preview as other `preview` commands do:

```console
piquelctl preview history blog feat/login
piquelctl preview restore blog feat/login <deployment-id>
```

There is no restore in the manifest: it describes what to deploy, not which
deployment to return to.

## What a restore deploys

A restore deploys what the earlier deployment ran: its manifest with the
values its variables had, its images, and the versions of its secrets.
piqueld fetches and builds nothing, and never uses a newer secret version.
It works for any environment, including
[promoted ones](environments.md#promote-releases), and starts a
[stopped](environments.md#stop-an-environment) environment again when you
request the restore yourself.

The restored deployment becomes the one piqueld keeps running. The saved
configuration doesn't change, though: the environment's next deployment
deploys its source again, as does the next push to its branch when it
[deploys on push](deploy-on-push.md#deploy-every-push). piqueld also deploys a
push it hasn't processed yet, such as one it missed while it was stopped.
Fix the cause, or revert it in the repository, before you deploy again.

> **Warning:** a restore never runs [jobs](jobs.md), and doesn't revert data.
> Volumes keep their contents, and the migrations that ran since stay
> applied: running the earlier deployment's migrations against newer data is
> what a restore avoids. So the restored version must work with the data as
> it is. Write migrations in steps that the previous version still runs
> against, such as adding a column before the code that needs it.

A promoted environment can also
[deploy an earlier release](environments.md#deploy-an-earlier-release).
Promotion uses the target environment's variables from that release's
manifest and the current versions of its secrets.

## Stop a rollout in progress

To abandon a deployment while it rolls out, restore the environment's last
successful deployment. The restore stops the rollout and returns the
environment to that deployment.

- **In the dashboard**, open the deployment tagged **Last successful** on the
  environment's **Deployments** tab, and select **Restore**.
- **With `piquelctl`**, restore the deployment `env history` marks
  `last successful`:

  ```console
  piquelctl env restore hello production <last-successful-deployment-id>
  ```

- **With the API**, post its ID to the
  [restore endpoint](../reference/api.md#restoring-a-deployment).

There is no separate cancel. Any new deployment, restore or promotion of the
environment supersedes the rollout in progress: piqueld stops its work, and
its history records it as `superseded`.

When no deployment has succeeded yet, there is nothing to restore.
[Stop](environments.md#stop-an-environment) the environment instead: the
deployment in progress carries on with no replicas, so its services scale to
zero.

## Roll back failed rollouts automatically

A rollout fails when Docker pauses it because a new container exited, or
failed its [health check](services.md#health-checks), soon after it started.
It also fails when a service the rollout waits for doesn't become ready in
time, such as when its new containers can't be scheduled. The daemon's
[`reconciliation.convergence_timeout_seconds`](../reference/daemon-settings.md#reconciliationconvergence_timeout_seconds)
sets how long it waits, 2 minutes by default. Each environment chooses what
happens then:

- **Automatic** restores the environment's last successful deployment at once,
  keeping the environment stopped if you stopped it during the rollout.
- **Manual** leaves the environment on the failed deployment until you deploy
  it again or restore a deployment.

[Promoted environments](environments.md#promote-releases) roll back
automatically unless you choose otherwise. The others don't, and previews are
never rolled back. To have `production` roll back on its own:

- **In the dashboard**, open the environment's **Settings** tab. In its
  **Rollback** card, set **When a rollout fails** to **Automatic: restore the
  last successful deployment**, then select **Save rollback**. The
  **Default: …** choice removes the setting.

  ![The Rollback card of hello's production environment, with When a rollout fails set to Automatic: restore the last successful deployment, above the Save rollback button](../../images/applications/rollback.png)

- **With `piquelctl`**, use
  [`env rollback`](../reference/cli-commands.md#piquelctl-env-rollback), with
  `automatic`, `manual`, or `default` to remove the setting:

  ```console
  piquelctl env rollback hello production automatic
  ```

- **In the manifest**:

  ```toml
  [spec.environments.production]
  rollback = "automatic"
  ```

The dashboard and `piquelctl` save the setting in the application's manifest.
piqueld reads it from the manifest the environment deploys, though, so when a
change applies depends on where the environment gets its manifest:

- In an application without a manifest repository, an environment that
  isn't promoted uses it at once.
- In an application that [reads its manifest from a
  repository](deploy-on-push.md#edit-a-repository-backed-application), an
  environment that follows the repository's branch uses it from its next
  deployment. A push that changes the manifest file replaces the setting, so
  set it in the file too.
- An environment that follows another branch reads the manifest file on that
  branch. Set `rollback` there, then deploy the environment.
- A promoted environment reads the release it receives. A change applies once
  its source deploys a release with it, and you promote that release.

A rollback is a restore: a new deployment that runs no jobs and doesn't
revert data, as [the warning above](#what-a-restore-deploys) describes. Its
**Origin** reads "Rolled back from deployment" with the failed deployment's
ID, then the ID of the one it restored. The failed deployment keeps its own
outcome, so its history still shows what went wrong.

piqueld rolls back each failed deployment once at most. It doesn't roll back:

- a rollback whose own rollout fails: the environment stays on it;
- a deployment that succeeded before, then fails when piqueld rolls it out
  again, such as to repair a service someone changed by hand;
- a deployment whose [job](jobs.md) fails: the job stops it before its
  services roll out, so they keep running the previous version.

Docker only notices a container that exits or fails its health check.
Without a health check, in the manifest or in its image, a container that
runs but doesn't serve requests looks healthy, so its rollout doesn't fail.
When an environment rolls back automatically, its plans warn about each
service that routes send traffic to but whose manifest declares no health
check. [Declare one](services.md#health-checks), unless the service's image
already defines one. The dashboard shows the warning in **Preview**, and, for
a promoted environment, in the plan that its **Promote from** button opens.
`piquelctl app plan` and `piquelctl env promote --plan` print it as
`rollback_without_health_check`.

## Check that it works

Repeat the request that failed. If the restored version works, correct the
saved configuration or revert the bad commit before resuming automatic
deployments. To undo the restore, restore the successful deployment you
were running before it, subject to the same data checks.

The restore appears at the top of the environment's **Deployments** tab, and
of `piquelctl env history`:

```text
operation-01a16da2c7d05b1e2f8a9c3d4e5f6a7b  succeeded  created 2026-10-24 11:30:27Z  (current, last successful)
  Origin: restored from deployment operation-01a16d9f8e3b7e6aa1f27c46d0b9a3c4
  Release: rel-01a16d9f90cf73f1b2a1e5d43e2c7f19
```

It runs the release of the deployment it restored.

## Troubleshooting

- **Restoring fails with `deployment_not_restorable`.** That deployment never
  succeeded. Restore one that did.
- **The deployment to restore isn't listed.** The list shows deployments a
  page at a time, so select **Load older deployments** until it appears. If it
  still isn't listed, piqueld removed it from the
  [deployment history](../operations/history.md#how-long-history-is-kept), and
  it can't be restored any more. By default, an environment keeps its newest
  50 deployments and those from the last 90 days. A preview's deployment can
  be removed once it finished over an hour ago, unless it is its current,
  latest or newest successful one; piqueld may then remove it during a later
  history pass. That page lists every deployment piqueld keeps, and how to turn
  pruning off.
- **Restoring fails with `image_unavailable`.** piqueld removed one of the
  deployment's images, and can't pull it again from a registry. The error
  names the service and image. piqueld keeps the images of each environment's
  last three successful deployments, and of a preview's current one:
  [`images.keep_deployments`](../reference/daemon-settings.md#imageskeep_deployments),
  in the daemon's configuration, changes that number. With a build machine,
  the build registry keeps the images of each environment's last
  [`images.registry_keep_deployments`](../reference/daemon-settings.md#imagesregistry_keep_deployments)
  successful deployments, 10 by default, which piqueld pulls again. An image
  piqueld built is never built again for a restore.
- **Restoring fails with `restore_secrets_unavailable`.** A secret version
  the deployment used was deleted since, or discarded by
  [key recovery](secrets-and-variables.md#if-the-secret-key-is-lost). The
  error lists the secrets. Deploy the environment instead.
- **Restoring fails with `secret_access_denied`.** The deployment mounts a
  stored secret that the environment may no longer mount.
  [Allow it](secrets-and-variables.md#choose-who-may-mount-a-stored-secret)
  again, or deploy instead.
- **A failed rollout wasn't rolled back.** Previews and manual environments
  aren't rolled back. The **Rollback** card shows the saved setting, but an
  environment of an application that reads its manifest from a repository,
  or a promoted one, uses the setting of the manifest it last deployed, as
  [rolling back automatically](#roll-back-failed-rollouts-automatically)
  describes. When piqueld can't roll back, because no earlier deployment
  succeeded or its images or secret versions are gone, the failed deployment
  records a `rollback_unavailable` event saying why. A deployment that failed
  with `convergence_timeout` is retried with a growing delay, so it records
  the event again on each attempt. To see it, open the deployment from the
  **Deployments** tab and select **All events** beside its live events. Fix
  the cause, then deploy again.
- **There is no Restore button.** The deployment didn't succeed, or it is
  the newest one and the environment runs it. Without `apps:deploy`, or
  `previews:deploy` for a preview, the dashboard doesn't offer it either.

[`piquelctl env restore`](../reference/cli-commands.md#piquelctl-env-restore)
lists the command's options, and the
[API reference](../reference/api.md#restoring-a-deployment) describes how a
restore works.

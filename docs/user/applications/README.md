# Applications

After [your first deployment](../getting-started/first-app.md), build an
application you can update without losing its data. Start with a web service
and a database, then decide how changes reach production.

## Keep the database across deployments

1. [Add the database and web server](services.md#set-it-up). Give each
   service a health check so you can tell when it's ready.
2. [Generate a database password](secrets-and-variables.md#generate-a-secret).
   Keep ordinary settings such as the hostname in
   [variables](secrets-and-variables.md#use-variables).
3. **Before writing any data**, [mount a volume](volumes-and-files.md#store-data-in-a-volume).
   A replacement container gets a fresh filesystem.
4. [Check the replicas](services.md#check-that-it-works) and
   [back up the volume](volumes-and-files.md#back-up-a-volume).

![The service's volume mounts, showing where data will live in the container](../../images/applications/volume-mounts.png)

## Run commands and connect services

- For a one-time check, [open a terminal](commands.md) in a running service.
- For a migration before each rollout, [add a job](jobs.md). Check
  [what a failure leaves behind](jobs.md#if-a-job-fails) before retrying.
- If a service belongs to another application, [connect the two](links.md)
  over a private network.

## Ship the next version

1. [Build the image from Git](git-builds.md). For a private repository,
   [connect GitHub](github.md). You can also [build on another machine](build-machine.md).
2. [Deploy on push](deploy-on-push.md) to staging. Use a
   [preview](previews.md) to try a branch separately.
3. [Promote the release you tested](environments.md#promote-releases).
   If a change breaks the site, [check the deployment](../operations/history.md)
   before you [restore an older version](restore.md).

# Docker reconciliation

Trace a deployment from the configuration a request captured to the
containers that serve it. Start in `apps/piqueld/src/reconcile/controller`
with the environment ID, operation ID and attempt. A retry changes the
attempt. A new deployment changes the operation ID even when it uses
the same configuration.

## Configuration and targets

When a deployment fails, ask three questions before changing the controller.

| Question | Evidence |
| --- | --- |
| What would a new deployment use? | The environment's source (saved manifest, tracked branch or promoted release) |
| What did this operation accept? | The deployment snapshot and any prepared digests |
| What should drift repair maintain? | The environment's active target |

### Repairing the active target

Saving a manifest leaves running work alone. During preparation,
`maintain_active` can still correct drift toward the old target.
Once the plan and jobs allow it, the controller makes the new target
durable **before** rolling out the remaining services. A repair after
that switch works from the new target. The switch and repair share a
mutation lock so a stale repair can't put the old version back.

## Intent and runtime status

**Current target** can point to a failed deployment. **Last successful**
can point to an older one. Neither tells you which tasks are healthy now.
Compare `Flags` in `crates/piqueld-store/src/deployment` with the
[observed services](../../user/operations/history.md). On restart, follow
the [persisted target](persistence.md) before interpreting a fresh
observation.

## Source resolution

A push wakes sync. It identifies the repository to check, while the
configured repository supplies the branch head. Within one preparation,
`repository::Revisions` keeps the manifest and builds on the same commit
for the same URL and branch. Re-reading a moving branch for each service
could mix revisions in one deployment.

A new deployment resolves sources again. A retry reuses prepared
digests when available. For a surprising cache hit, compare the
repository, commit and rendered build inputs across the application's
branches and environments. Check that the image is still available. A rebuild forces fresh Git builds.

## Promotion and restore

Promoting a release between environments is different from switching
the controller's active target. Compare the acceptance paths in
`crates/piqueld-store/src/promotion` and `restore`.

- Promotion reuses the release's images and runs the destination's
  rollout, including jobs.
- Restore creates a deployment from an earlier success, including its
  secret pins. It skips jobs. A removed secret version can prevent a
  restore even if the image is available.

Neither rewinds volume contents. A migration can make an old image
unsafe to run even when the controller can still restore it.

## Jobs before rollout

Trace the service dependencies in `reconcile/jobs.rs`. They can already
run the new configuration while the rest of the environment still has
the old target. A job that needs exclusive write access must wait for
the previous writers' containers to exit. Removing their Swarm services
alone leaves a race.

Check the recorded run and its pending cleanup separately on restart.
If the last job exited successfully before the daemon requested cleanup,
remove its service before starting the next job's dependencies. A later
run may still need to resume, even when earlier jobs succeeded.
Before removing a migration, cleanup checks for an exit since
the last poll. A superseded or timed-out job can finish during removal. If its exit
is unknown, keep its services down without marking the run successful.
While cleanup is pending, repair leaves the job's prerequisites
and the services it stopped alone. It can still repair unrelated services.

A failure to collect output must never cause a completed migration to
run again. Active-target repair checks every successful job since the
last promotion, including those of superseded deployments. It skips services
those jobs stopped, even while a replacement has no prepared target yet.

## Controller and retries

Follow `execute_operation` from observation through the
[planner](resource-planning.md). Each action leads to a fresh observation
and plan. There is no durable cursor to advance. To reproduce a failure,
restart between changing Docker and recording the outcome. The next
attempt must tolerate a change Docker already made.

A newer request can supersede an operation during a wait. Check which
intent still owns the mutation before treating a cancelled wait as a
failure. Exercise these boundaries in `apps/piqueld/tests/fake_docker`
with `just test --package piqueld --test fake_docker` from the repository root.

### Deadlines and logs

Separate time spent preparing sources from time waiting for a service
to converge. The same timeout diagnostic can cover different waits.
Use the operation error, phase and attempt together. See
[how the timeline is reconstructed](observability.md#timelines).

### Automatic rollback

Start at `rolls_back` in `reconcile/rollback.rs`. A failing rollout can
trigger a restore of the last success under automatic policy. Job
failures, repairs of a deployment that already succeeded and failures
of an automatic rollback don't start another automatic rollback.
Look for `rollback_unavailable` if the controller couldn't accept the
restore. Previews never roll back automatically.

Failure and acceptance of the restore commit together. Swarm's own
rollback would leave the failed target active in piqueld, so drift
repair could put the failed version back.

## Swarm and ownership

Tasks pin to the local manager's node ID so local images and volumes
stay on the right machine. The same resource
name can exist under another owner. Verify the labels before mutation.
For drift, compare the fields piqueld owns with what the Docker adapter
actually reads back. Run `just docker-test` to check engine behavior
that the fake can't establish.

### HTTP health probe

The daemon ships a static probe as a Swarm config. An HTTP check must
work in an image with no shell or HTTP tools. Exercise a fresh task and
a probe upgrade, including a task still using the old config. A previous
service spec can still reference the probe when the current one doesn't.

### Service files

Swarm configs are immutable. Changing the content or mode produces a
new config. Keep configs referenced by the previous spec too. Pruning
shares the mutation lock to protect the gap between creating a config
and attaching it to a service.
A matching name with conflicting content or ownership blocks reuse.

### Security settings

Check both directions of the Docker conversion. A change that writes
a hardening option but can't recognize it on observation can trigger
endless updates. A telemetry mount also changes which user runs the
container.

### Link networks

An importer owns the [link](../../user/reference/manifest.md#links)
network. Only the imported services join from the exporter. Recompute
links from both active targets when either changes. Replaying a saved
network list could restore access the exporter revoked.

### Stopped environments

A stop projects zero replicas onto the current plan. Starting restores
the configured counts without resolving sources again. A job already
in progress can still need running dependencies. Check job preparation
separately from steady-state replica counts.

### Telemetry sockets

An environment grant and a receiver declaration together authorize a
socket mount. A replacement must release the socket before its successor
binds it. See [the receiver's lifecycle](observability.md#receiving-telemetry-in-an-application).

## Ingress coordination

Apply new destinations after convergence. Keep the old attachments
until the [gateway](ingress.md) accepts the replacement. Explicit
withdrawals happen earlier so a failed replacement doesn't keep a
removed route public. Services still update in place. Keeping a route
doesn't guarantee that an old replica remains available.

## Deletion

A successful remove request to Docker is insufficient. Observe again
until the owned services and networks are gone. Ordinary volumes detach.
Deleting a preview removes its own volumes and waits for removal.
A network can take time to release after its tasks stop. Retry outside
the mutation lock. The operation stays running through cleanup of
retained secrets and configs before the store drops the records.

## Image retention

Before changing `reconcile/images.rs`, account for images needed by
running tasks, in-flight deployments, promotion sources and recovery.
Read the retention roots in one snapshot. A target that becomes active
and then gets replaced between reads could escape both queries. A
decode failure must stop cleanup.

Operations, promotions and restores exclude cleanup while reusing
images. A registry digest may be pulled
again, while a local build can be the only copy. Test cleanup against a
concurrent restore and an image owned by another installation.

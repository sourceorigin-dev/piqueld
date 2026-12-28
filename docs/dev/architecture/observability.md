# Observability

Use the operation ID to connect a request to its rollout. The audit trail
can show an allowed request even when the deployment fails. Acceptance
and execution happen at different times.

## Trace a report across records

1. Find the caller and operation ID in the [audit trail](../../user/operations/audit.md).
2. Open the [deployment](../../user/operations/history.md) and check the
   attempt number. A retry can reuse the same operation ID.
3. Match the attempt, phase and resource in its events and diagnostic.
   For a missing record, check [which resource owns it](#ownership-and-retention).
4. Investigate delivery separately. An event can exist even if no
   [notification](#notifications) or [telemetry](#telemetry-export)
   reached the receiver.

## History and diagnostics

Start in `crates/piqueld-store/src/observability` for the event and in
`crates/piqueld-core/src/timeline` for what the reader sees. The journal
is the common input to live updates and a deployment reopened later.
A saved edit can have application scope with no environment. Record the
field and resource without copying the value into history.

Before a journaled Docker or gateway mutation, `action_requested` must
commit. After a crash, `action_outcome_unknown` means the request may
have taken effect. Inspect live state before retrying.

If the store itself is unavailable, look up the diagnostic ID in the
daemon log. Writing the failure to the same database can fail too.
Keep raw engine responses, command arguments and webhook URLs out of
diagnostics.

### Timelines

The timeline reconstructs completed work from action events. A fresh
plan replaces the steps still to come. When a step disappears, replay
the events for **one attempt** through `Timeline::apply` before changing
the dashboard. A requested operation can have no phase yet.

Swarm can fill in defaults on a service and omit them on its tasks.
Comparing the two specs can't reliably tell old tasks from replacements.
Check task creation against the service update instead. A handover
between observations can hide a gap. Claim overlap only when both old
and new tasks were observed serving together.

## Audit trail

Follow a write into `crates/piqueld-store/src/audit`. The allowed audit
record commits with the change. If appending it fails, the change must
roll back too. A separate write after the transaction would leave a gap
on a crash. Routine dashboard polling can appear only in daemon logs.

Refusals and sensitive reads use a bounded background queue. A gap
marker counts dropped records. For a new write route run
`just test --package piqueld every_write_route_records_its_changes_or_changes_nothing`
at the checkout root to check its audit classification.

### Tamper evidence

Pruning verifies and removes an expired prefix of the chain. Its final
link anchors the remaining records. A clock change can put an expired
record after a newer one. Deleting that record in isolation would break
verification. Check continuity across a prune and a restart. Verification
alone can't establish who wrote a database.

## Ownership and retention

An environment ID gives context. Scope determines deletion. Removing an
environment removes its deployment and build history, while its events
can remain with the application. Daemon events can also outlive the
application. Check pending deliveries, open incidents and executing
actions before treating an old event as a pruning bug.

## API and dashboard

Compare the stored events with the API response for the same caller and
attempt. For a live-only discrepancy, check the stream's read after
`Store::written` and the [access recheck](authorization.md#long-lived-connections).
For a discrepancy after reload, replay the journal from the beginning.

## Notifications

Start in `crates/piqueld-store/src/observability/notifications.rs`.
Distinguish a missing event from an incident already reported and a
delivery still pending. Recovery needs positive evidence. Silence alone
can't establish it.

A service or dependency failure needs continuous observation. Daemon
downtime doesn't count. A recovery waits for the paired failure delivery
to finish retrying and only goes to a receiver that acknowledged it.
The delivery client ignores proxy settings and refuses redirects to
avoid forwarding a private webhook URL.

A file destination takes precedence by name even when disabled. Pending
deliveries belong to a particular receiver. Replacing it must never
send the old receiver's backlog to the new URL. Exercise replacement
and restart together when changing delivery identity.

## Telemetry export

The [collector setup guide](../../user/operations/telemetry.md) covers
configuration. When changing a saved endpoint, follow the test export
through the write transaction. A successful test of one set of headers
can't authorize saving a different set, or sending those headers to
another endpoint.

### Container telemetry

The daemon observes service tasks, jobs and ingress containers. A
collector can receive output from other applications without access to
Docker. Under `apps/piqueld/src`, follow collection in
`api/service/telemetry/containers.rs` and delivery in
`telemetry/containers.rs`. A receiver's own output can go to the
external collector but never to an application receiver.

The restart cursor waits for every queued copy to be sent or dropped.
A restart can repeat a line. Turning collection off forgets the cursor
and re-enabling starts from the present.

### Delivery and status

Follow each destination separately in `apps/piqueld/src/telemetry`.
A full queue drops new records. A rejected batch can be lost. Waiting
for a collector inside the reconciliation path would turn an export
outage into a deployment outage.

### Receiving telemetry in an application

The daemon can't reach the overlay directly. It shares a socket directory
with the selected service. Two replicas can't own the same socket, so a
replacement stops the old receiver first. The environment owns the grant.
Promotion doesn't transfer it, and previews can't receive it. See
[telemetry sockets](docker-reconciliation.md#telemetry-sockets) and
[the example stack](../../user/operations/observability-stack.md).

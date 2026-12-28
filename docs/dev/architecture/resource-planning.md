# Resource compilation and planning

For an unexpected Docker action, reproduce the decision in
`crates/piqueld-core/src/planner.rs` with the desired resources and
a single observation. The planner needs no running engine.

## Trace an unexpected action

1. Check the environment ID and resolved digests. Two environments can
   share a manifest and have different targets.
2. Reconstruct the inputs at the time of the decision. Links, ingress,
   telemetry grants and stopped state can change after the target was prepared.
3. Compare the fields piqueld owns with what the adapter observed.
   Reorder the observation and check that the decision stays the same.
4. Apply the expected change to the observation and plan again.
   Once the resources converge, the plan should request no further work.

A preview describes a possible transition. It can show that a source
needs resolution without fetching it. Its redacted actions can't serve
as an execution plan. The [controller](docker-reconciliation.md#controller-and-retries)
plans again after each action.

## Ownership and cleanup

A matching name alone never authorizes a mutation. Give the planner
a foreign resource with the expected name and check that it reports
a conflict. Keep obsolete backends until replacements converge.
Explicit [route withdrawals](docker-reconciliation.md#ingress-coordination)
happen at target promotion or the start of deletion. They share the
convergence deadline but need no replacement backend.

Add a case in `crates/piqueld-core/tests/resource_planning` and run
`just test --package piqueld-core --test resource_planning` at the
checkout root.

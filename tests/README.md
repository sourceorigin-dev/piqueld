# Cross-cutting tests

Integration tests live beside the crate that owns the seam they exercise; see
[contract coverage](../docs/dev/contract-coverage.md) for where each contract is
tested. This directory holds the tests that belong to no crate.

`playwright/` holds the [browser tests](playwright/README.md), which drive the
embedded dashboard.

`typescript/` uses [`@piqueld/client`](../packages/piqueld-client/README.md) as a
separate package would, and proves the
[TypeScript workspace's](../docs/dev/typescript.md) lint configuration
rejects what it should. `just ts-check` runs both.

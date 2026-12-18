# Cross-cutting tests

Focused integration tests live beside the crate that owns the seam they exercise.
The daemon tests cover a fresh SQLite lifecycle, the real Docker abstraction with
an in-memory fake, and an opt-in isolated Docker qualification. The client tests
cover the loopback TCP and Unix-socket transports. This directory holds the
[Playwright browser tests](playwright/README.md), which drive the embedded
dashboard. See [contract coverage](../docs/dev/contract-coverage.md) for where each
contract is tested.

`typescript/` proves the [TypeScript workspace's](../docs/dev/typescript.md)
lint configuration rejects what it should; `just ts-check` runs it.

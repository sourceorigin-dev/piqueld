# Contract coverage

Choose a test by the boundary where a regression would be visible.
Start at the checkout root. Search for an existing case with the same
field, command or error before adding a new fixture.

| Question | Where to test it |
| --- | --- |
| Does input normalize or fail as intended? | `crates/piqueld-core/tests` with a manifest fixture |
| Does a request check access and return the right response? | `apps/piqueld/tests/api_contract` |
| Can a retry or restart repeat a side effect? | `apps/piqueld/tests/fake_docker` and `apps/piqueld/tests/persistence.rs` |
| Does a client expose the change correctly? | `crates/piqueld-client/tests`, `apps/piquelctl/tests/cli` or the [browser tests](architecture/dashboard.md#browser-tests) |
| Does every `piquelctl` command in the docs and hints exist? | `apps/piquelctl/tests/documented_commands.rs` |
| Does Docker report what the planner expects? | [Shared engine scenarios](validation.md#docker-test-suites) |

For changes that cross client boundaries, run `just test-wasm` for the
browser transport and `just ts-check` for TypeScript consumers.

For example, to change what an unauthorized caller sees, start with
`just test --package piqueld --test api_contract authorization`. Include
a hidden application and a missing application. Check the test count
before trusting a filter. Use [coverage](validation.md#test-coverage)
to see which branches ran.

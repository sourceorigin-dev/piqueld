# Dashboard

Start from a label in `apps/piqueld-ui/src/browser` and follow the event
handler into the state it changes. For an unexpected response, follow
the request through [the shared client](dependency-flow.md#shared-types-and-clients).

## Choose a feedback loop

Run these commands from the checkout root.

| Change | First check |
| --- | --- |
| Draft state or a transformation independent of the browser | `just test --package piqueld-ui` |
| A component or browser-only code | `just ui-check` |
| Browser transport | `just check-wasm` includes the client tests. Run them with `just test-wasm`, `wasm-bindgen-test-runner` and a WebDriver. |
| Navigation, passkeys or interaction across pages | [Browser tests](#browser-tests) |

## Development

Run `just dev`, open the [worktree dashboard](../development.md#browser)
and use `just dev wait` from a second terminal after an edit. Refresh
the page once the new daemon is ready. A browser tab can keep running
the old WebAssembly until you reload it.

## Production assets

The bundle is embedded at build time. For a missing or stale page, check
which binary is serving the request before debugging the component.

- In a checkout, `just build-embedded` builds the daemon with the dashboard.
  If `PIQUELD_DASHBOARD_WASM` is set, the build uses that module and skips
  compiling local dashboard changes. [ADR 0002](adr/0002-cargo-built-dashboard.md)
  explains why Cargo builds the bundle.
- Keep `apps/piqueld-ui/assets` for icons referenced by the HTML shell.
  mdBook shares that directory. Register new stylesheets in
  `STYLESHEETS` in `apps/piqueld/build/dashboard.rs`.
- The published daemon crate carries a prebuilt bundle. A binary built
  without any bundle serves only the API and other daemon endpoints.
- The browser revalidates the shell. Its content-hashed assets can stay
  cached. Check a fresh request to a nested dashboard URL as well as a
  transition from the home page.

## Browser tests

Run `just setup-playwright` once, then `just test-playwright`. The
[suite](https://github.com/sourceorigin-dev/piqueld/tree/main/tests/playwright)
uses an isolated fixture. For a CI-only failure, inspect the trace and
screenshot from the browser job. For a changed guide illustration, follow
the [screenshot procedure](../documentation.md#screenshots).

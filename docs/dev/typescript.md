# TypeScript packages

The [Playwright browser tests](https://github.com/sourceorigin-dev/piqueld/tree/main/tests/playwright),
the API client in `packages/piqueld-client` and the [mobile app](mobile.md) in
`apps/piqueld-mobile` share a pnpm workspace.
Run the recipes from the repository root.

- For an existing package, [check the change](#check-a-change).
- For a changed API response, [regenerate the types](#generated-code)
  before debugging a consumer's type error.
- For new code, decide whether to [add a dependency](#add-a-dependency)
  to an existing package or [create a package](#add-a-package).

## Before you start

Use Node.js and pnpm from `nix develop`, or match the versions in
the workspace. Run `just setup-typescript` to install the locked packages
without running install scripts.

## Check a change

Run `just ts-check` for formatting, lint, types and package tests.
It also [tests the client tarball](releasing.md#typescript-client) in a
temporary npm project. In the workspace, `@piqueld/client` stays private
and exports its TypeScript source directly. Only the tarball has the public
manifest and compiled exports.

Use `just ts-fmt` to format and `just ts-audit` to check dependencies.
[Browser tests](architecture/dashboard.md#browser-tests) run separately.

## Add a package

1. Create `packages/<name>/package.json`, named `@piqueld/<name>`, with
   `"private": true`, `"type": "module"`, a `typecheck` script that runs
   `tsc`, and `typescript` as a development dependency, at the version the
   root `package.json` pins.
2. Create `packages/<name>/tsconfig.json`, extending `../../tsconfig.base.json`.
   It may add `lib` or `types`, and loosens none of the base's checks.
3. Install from the root, to record the package in `pnpm-lock.yaml`:

   ```console
   just ts-install
   ```

4. To test it, add `packages/<name>/test/tsconfig.json`, extending
   `../../../tsconfig.base.json` and adding `"types": ["node"]`, and tests
   named `test/*.test.ts` that use `node:test`. Make its `typecheck` script
   `tsc && tsc -p test`.
5. Run `just ts-check`.

`pnpm-workspace.yaml`, `.prettierignore`, `eslint.config.js` and
`.github/filters.yml` already cover `packages/*` and `apps/piqueld-mobile`.

## Add a dependency

From the root, use the package name without `@piqueld/`, for example
`mobile`. The recipe pins the exact version.

```console
just ts-add <name> <dependency>
```

By default, pnpm requires releases to be at least two weeks old. The
`minimumReleaseAgeExclude` list in `pnpm-workspace.yaml` names the exact
versions exempt from that wait. pnpm refuses peer dependency ranges that
don't match.

## Generated code

Generated TypeScript, such as `@piqueld/client`'s API types in
`packages/piqueld-client/src/generated/`, is written by `just generate` and
never edited by hand;
`just openapi-check` fails while it is stale. `tsc` checks it with the rest of
its package, declaration files included, as the base sets `skipLibCheck` to
`false`. Add it to the ignores in `eslint.config.js` and to
`.prettierignore`, since the generator owns its style.

## Limits

The mobile app sets `skipLibCheck`: the declarations Expo and React
Navigation ship don't compile under `exactOptionalPropertyTypes`. Only
declaration files are skipped, so the app's sources and the client's, which
it imports as `.ts`, are checked as strictly as the rest.

The Playwright tests keep their own `tsconfig.json`, and `just ts-check`
type-checks them with it. Prettier and ESLint skip them.

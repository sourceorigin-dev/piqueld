# TypeScript packages

The TypeScript code lives in one pnpm workspace: the API client package in
`packages/piqueld-client`, the [mobile app](mobile.md) in
`apps/piqueld-mobile`, and the [Playwright browser tests](https://github.com/sourceorigin-dev/piqueld/tree/main/tests/playwright).
This page shows how to install, check and add to it.

## Before you start

You need Node.js 24 and pnpm. `nix develop` provides both, and pnpm switches
itself to 12.10.1, the version `package.json` pins. Install the locked packages, from the repository
root:

```console
just setup-typescript
```

It runs `pnpm install --frozen-lockfile --ignore-scripts`: pnpm installs
exactly what `pnpm-lock.yaml` records, and runs no install scripts.

## Check a change

```console
just ts-check
```

It installs the packages if they are missing, then runs `pnpm check`:

1. Prettier checks the formatting. `just ts-fmt` formats.
2. ESLint lints with typescript-eslint's strict and stylistic type-checked
   rules, and fails on any warning. Among them, it rejects `any`, unsafe
   assignments, calls and member access, unhandled promises, `switch`
   statements missing a union case, and conditions on values that aren't
   booleans. A suppression comment must say why, and one that suppresses
   nothing fails.
3. `tsc` type-checks each package, with the flags in `tsconfig.base.json`,
   such as `strict`, `noUncheckedIndexedAccess` and
   `exactOptionalPropertyTypes`.
4. `node --test` runs each package's `test/*.test.ts`, and
   `tests/typescript/*.test.ts`: tests that use the packages as a separate
   consumer would, and `strictness.test.ts`. That one lints fixtures that each
   break one rule, an unsafe assignment and a missing union case, and fails
   unless ESLint reports that rule.

`just ts-audit` checks the locked packages for advisories. CI's `typescript`
job runs both recipes, and `just check-changed` runs them when a change
matches the `typescript` filter in `.github/filters.yml`.

## Add a package

1. Create `packages/<name>/package.json`, named `@piqueld/<name>`, with
   `"private": true`, `"type": "module"`, a `typecheck` script that runs
   `tsc`, and `typescript` as a development dependency, at the version the
   root `package.json` pins.
2. Create `packages/<name>/tsconfig.json`, extending `../../tsconfig.base.json`.
   It may add `lib` or `types`, and loosens none of the base's checks.
3. Install from the root, to record the package in `pnpm-lock.yaml`:

   ```console
   pnpm install
   ```

4. To test it, add `packages/<name>/test/tsconfig.json`, extending
   `../../../tsconfig.base.json` and adding `"types": ["node"]`, and tests
   named `test/*.test.ts` that use `node:test`. Make its `typecheck` script
   `tsc && tsc -p test`.
5. Run `just ts-check`.

`pnpm-workspace.yaml`, `.prettierignore`, `eslint.config.js` and
`.github/filters.yml` already cover `packages/*` and `apps/piqueld-mobile`.

## Add a dependency

Pin it exactly, from the root:

```console
pnpm --filter @piqueld/<name> add --save-exact <dependency>
```

pnpm resolves only releases at least two weeks old (`minimumReleaseAge` in
`pnpm-workspace.yaml`), and refuses peer dependency ranges that don't match.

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

The Playwright tests keep their own `tsconfig.json`, and `pnpm check`
type-checks them with it. Prettier and ESLint skip them.

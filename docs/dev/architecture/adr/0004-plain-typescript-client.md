# ADR 0004: The TypeScript client returns plain results, without Effect

Status: accepted, 2026-12-18.

## Context

`@piqueld/client` is the API client of the mobile app and other TypeScript
callers. It must report each failure a caller handles differently: the
readiness endpoint's 503, a permission denial, a cancelled request and a
transport failure. The app also polls: a device sign-in, for example, polls
`authDevicePoll` until it completes, slowing down when told to, retrying
transport failures and stopping when the user cancels.

[Effect](https://effect.website) models errors in types, and has schedules for
retries and interruption for cancellation. The alternative is
`openapi-fetch`'s typed calls, a discriminated `Result` and the platform's
`AbortSignal`.

## Decision

The client returns plain discriminated results and takes an `AbortSignal`.
It has one runtime dependency, `openapi-fetch`.

`settle` turns a call into a `Result`: its data, or a `Failure` whose `kind`
is `not_ready`, `denied`, `api`, `invalid_response`, `cancelled` or
`transport`. It never rejects. Callers cancel through each call's `signal`.

We compared both on device polling, with the same fake transport: slow-down,
transport retries, expiry and cancellation. Both behaved the same, in about
the same number of lines. Bundled with esbuild and minified, the Effect 4.2.1
version cost about 14 times what all of `openapi-fetch` 0.17.0 does, gzipped:

| Bundle                      | Minified | Gzipped |
| --------------------------- | -------: | ------: |
| Plain polling loop          |    606 B |   380 B |
| Effect polling              |   104 KB |   36 KB |
| `openapi-fetch`, for scale  |   6.6 KB |  2.6 KB |

## Consequences

- Any TypeScript caller uses the client without learning a runtime: a
  `switch` on `failure.kind`, which the workspace's lint requires to be
  exhaustive.
- Polling, retries and caching are the caller's. In the mobile app, TanStack
  Query already does them: `refetchInterval` polls, `retry` and `retryDelay`
  retry, and it passes each query a `signal` that cancels it. Effect's
  schedules and interruption would repeat that.
- A caller that wants Effect can wrap a call itself: `settle` never rejects,
  and every call takes a `signal`.

## Alternatives considered

- **Effect in the client's API.** Rejected: it would make Effect every
  caller's runtime, at 36 KB gzipped, to simplify code no shorter than the
  plain version, overlapping TanStack Query.
- **Effect inside the client only.** Rejected: callers would still pay its
  bundle, and cancellation would need mapping back to `AbortSignal`, since an
  interrupted `Effect.runPromise` rejects with a generic error.

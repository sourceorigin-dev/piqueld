# @piqueld/client

The piqueld HTTP API client for TypeScript apps, such as the mobile app. It is
a private package of the [TypeScript workspace](../../docs/dev/typescript.md):
its packages import its TypeScript sources directly, with no build step. It
runs wherever `fetch` does, and depends only on `openapi-fetch`.

## Make requests

```ts
import { createClient, settle } from "@piqueld/client";

const client = createClient({
  baseUrl: "https://piqueld.example.ts.net",
  authorization: () => `Bearer ${token}`,
});

const result = await settle(
  client.GET("/api/v1/environments/{id}", { params: { path: { id } }, signal }),
);
if (result.ok) {
  console.log(result.data.data.name, result.requestId);
} else {
  switch (result.failure.kind) {
    // ...
  }
}
```

- `createClient` takes the daemon's `baseUrl`, and optionally the `fetch` to
  send requests with and an `authorization` function, called for each request
  that sets no `Authorization` header of its own.
- A body is sent as JSON. To send a secret's raw bytes or a TOML manifest, set
  the request's `Content-Type`, such as `application/octet-stream`: the body
  then goes as it is. A response is read as JSON; pass `parseAs: "text"` for
  a TOML manifest, or `parseAs: "stream"` for an event stream.
- `GET`, `POST`, `PUT`, `PATCH` and `DELETE` take a path template, its
  parameters, a body and query typed from the daemon's OpenAPI document, and
  an `AbortSignal`. Leaving out a path parameter is a type error.
- `settle` turns a call into a `Result`, and never rejects. On success it
  holds the response's `data`, `status` and `requestId`. Otherwise its
  `failure.kind` says what went wrong:

  | `kind`             | When                                                                       |
  | ------------------ | -------------------------------------------------------------------------- |
  | `not_ready`        | The readiness endpoint answered 503; `readiness` says why.                 |
  | `denied`           | A 403: the caller may not, or must sign in with a passkey again.           |
  | `api`              | Any other error response, with its `error.code` and `error.request_id`.    |
  | `invalid_response` | A response that isn't the API's: a proxy's page, or a success not in JSON. |
  | `invalid_request`  | A path parameter no URL can carry, such as `..`: nothing was sent.         |
  | `cancelled`        | The call's `signal` aborted, with its `reason`.                            |
  | `transport`        | The request couldn't be sent, or its response read.                        |

The client neither retries nor polls: TanStack Query, or the caller, does.
[ADR 0004](../../docs/dev/architecture/adr/0004-plain-typescript-client.md)
says why it uses neither Effect nor any other runtime.

## Paths and types

```ts
import { operationPath, routes, type Schemas } from "@piqueld/client";

operationPath("getEnvironment", { id: "my env" }); // "/api/v1/environments/my%20env"
routes.getEnvironment; // { method: "get", path: "/api/v1/environments/{id}" }
type Environment = Schemas["EnvironmentView"];
```

- `Schemas`, `paths` and `operations` are the API's types, generated from the
  daemon's OpenAPI document by `openapi-typescript`.
- `routes` holds each operation's method and path template, under its
  operation ID in lower camel case, as `piqueld_client::paths` names it in
  snake case.
- `operationPath` builds an operation's path, for a link or an event stream.
  Leaving out one of its path parameters is a type error. It escapes each
  parameter with `encodePath`, byte for byte as the Rust client does, and the
  client's requests escape theirs the same way. A parameter that is empty,
  `.` or `..` throws a `TypeError`: URL parsers would drop it or resolve it
  against the segment before, so the request would reach another path.

`just generate` writes `src/generated/`; never edit it by hand.

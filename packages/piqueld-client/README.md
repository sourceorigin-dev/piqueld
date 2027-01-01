# @piqueld/client

Use the piqueld HTTP API from an ES module with Fetch support, such as a
Node.js 24 application. The Apache-2.0 package includes JavaScript and
TypeScript declarations. Its only runtime dependency is `openapi-fetch`.

Install the stable version matching your daemon, replacing `<version>` with
its version without the leading `v`.

```console
npm install --save-exact @piqueld/client@<version>
```

The client follows [piqueld's version policy](https://github.com/sourceorigin-dev/piqueld/blob/main/docs/dev/releasing.md#versions).
Before 1.0, minor versions can break compatibility. There are no nightly
npm packages. Import all public values and types from `@piqueld/client`.

## Make requests

Supply a daemon URL, a bearer token and an environment ID. The caller can
cancel the request with an `AbortSignal`.

```ts
import { createClient, settle, type Schemas } from "@piqueld/client";

export async function environmentName(
  baseUrl: string,
  token: string,
  id: string,
  signal: AbortSignal,
): Promise<string> {
  const client = createClient({ baseUrl, authorization: () => `Bearer ${token}` });
  const result = await settle(
    client.GET("/api/v1/environments/{id}", { params: { path: { id } }, signal }),
  );
  if (!result.ok) throw new Error(result.failure.kind);
  const environment: Schemas["EnvironmentView"] = result.data.data;
  return environment.name;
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
  | `invalid_request`  | A path parameter is invalid. The client sent no request.                   |
  | `cancelled`        | The call's `signal` aborted, with its `reason`.                            |
  | `transport`        | The request couldn't be sent, or its response read.                        |

The client neither retries nor polls: TanStack Query, or the caller, does.
[ADR 0004](https://github.com/sourceorigin-dev/piqueld/blob/main/docs/dev/architecture/adr/0004-plain-typescript-client.md)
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
  client's requests escape theirs the same way. A backslash becomes `%5C`.
  For an empty parameter, `.` or `..`, `operationPath` throws a `TypeError`
  and `settle` reports `invalid_request` without sending the request.

`just generate` writes `src/generated/`; never edit it by hand.

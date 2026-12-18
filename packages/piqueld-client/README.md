# @piqueld/client

The piqueld HTTP API client for TypeScript apps, such as the mobile app. It is
a private package of the [TypeScript workspace](../../docs/dev/typescript.md):
its packages import its TypeScript sources directly, with no build step.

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
- `operationPath` builds an operation's path. Leaving out one of its path
  parameters is a type error. It escapes each parameter with `encodePath`,
  byte for byte as the Rust client does.

`just generate` writes `src/generated/`; never edit it by hand.

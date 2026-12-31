/**
 * The piqueld HTTP API client for TypeScript apps, such as the mobile app.
 * Its operations and types are generated from the daemon's OpenAPI document.
 */

import type { components } from "./generated/openapi.ts";

export {
  createClient,
  isReadiness,
  settle,
  type Client,
  type ClientOptions,
  type ErrorBody,
  type Failure,
  type ReadinessStatus,
  type Result,
} from "./client.ts";
export type { components, operations, paths } from "./generated/openapi.ts";
export {
  encodePath,
  operationPath,
  routes,
  type Operation,
  type OperationName,
  type OperationRoute,
  type PathArguments,
} from "./paths.ts";

/** The API's schemas, by name. */
export type Schemas = components["schemas"];

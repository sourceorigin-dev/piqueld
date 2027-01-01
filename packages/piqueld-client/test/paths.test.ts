/**
 * Path builders escape parameters as the Rust client does, by the vectors
 * its `path_escaping` test also reads, and reject missing parameters.
 */

import assert from "node:assert/strict";
import { test } from "node:test";

import { operationPath } from "@piqueld/client";
import vectors from "./path-escaping.json" with { type: "json" };

await test("path parameters escape as the Rust client does", () => {
  for (const { segment, encoded } of vectors.encoded) {
    assert.equal(
      operationPath("getEnvironment", { id: segment }),
      `/api/v1/environments/${encoded}`,
    );
  }
  for (const segment of vectors.rejected) {
    assert.throws(() => operationPath("getEnvironment", { id: segment }), TypeError);
  }
});

await test("integer path parameters are written in decimal", () => {
  assert.equal(operationPath("buildLogs", { id: 42 }), "/api/v1/builds/42/logs");
});

await test("a missing path parameter throws when the types are bypassed", () => {
  assert.throws(() => {
    // @ts-expect-error -- getEnvironment needs its id.
    operationPath("getEnvironment");
  }, TypeError);
});

/** Calls that must not type-check; never run. */
export function rejectedPathArguments(name: "listApplications" | "getEnvironment") {
  // @ts-expect-error -- the parameters object must hold id.
  operationPath("getEnvironment", {});
  // @ts-expect-error -- getEnvironment has no app parameter.
  operationPath("getEnvironment", { id: "web", app: "web" });
  // @ts-expect-error -- listApplications takes no path parameters.
  operationPath("listApplications", { id: "web" });
  // @ts-expect-error -- getEnvironment, one of the names, needs its id.
  operationPath(name);
}

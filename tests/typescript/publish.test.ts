/** A failed release may have reached npm before the runner lost its connection. */

import assert from "node:assert/strict";
import { test } from "node:test";

import { name, spec, tarball, version } from "../../packages/piqueld-client/release/client.ts";
import { publish } from "../../packages/piqueld-client/release/publish.ts";

await test("a retry verifies an immutable publication and never replaces it", () => {
  const versions = ["0.0.1"];
  let uploads = 0;
  function npm(command: string, target: string, field: string): string {
    if (command === "publish") {
      assert.equal(target, tarball);
      uploads++;
      versions.push(version);
      throw new Error("connection lost after upload");
    }
    assert.equal(command, "view");
    if (field === "versions") {
      assert.equal(target, name);
      return JSON.stringify(versions);
    }
    assert.equal(target, spec);
    assert.equal(field, "dist.integrity");
    return "sha512-original";
  }

  assert.throws(() => {
    publish("sha512-original", npm);
  }, /connection lost/);
  publish("sha512-original", npm);
  assert.throws(() => {
    publish("sha512-changed", npm);
  }, /integrity mismatch/);
  assert.equal(uploads, 1);
});

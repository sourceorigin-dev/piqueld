/** Publish only a new stable version of the already bootstrapped npm package. */

import assert from "node:assert/strict";
import { execFileSync } from "node:child_process";

import { integrity, name, spec, tarball, version } from "./client.ts";

export function publish(expected: string, npm: (...args: string[]) => string): void {
  const versions: unknown = JSON.parse(npm("view", name, "versions", "--json"));
  assert.ok(Array.isArray(versions) && versions.length > 0, `Bootstrap ${name} manually first`);
  if (!versions.includes(version)) {
    npm("publish", tarball, "--access", "public", "--ignore-scripts");
  }
  const published = npm("view", spec, "dist.integrity");
  assert.equal(
    published,
    expected,
    `${spec} integrity mismatch: registry ${published}, packed ${expected}`,
  );
  console.log(`Verified ${spec} (${published})`);
}

if (import.meta.main) {
  assert.equal(process.env.GITHUB_REF, `refs/tags/v${version}`);
  publish(integrity(), (...args) => execFileSync("npm", args, { encoding: "utf8" }).trim());
}

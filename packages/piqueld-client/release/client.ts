/** The public artifact of the workspace version, built at the checkout root. */

import assert from "node:assert/strict";
import { createHash } from "node:crypto";
import { readFileSync } from "node:fs";
import { resolve } from "node:path";

import client from "../package.json" with { type: "json" };

export const { name, type, dependencies } = client;
const workspace = readFileSync("Cargo.toml", "utf8");
const match = /^version = "(\d+\.\d+\.\d+)"$/m.exec(workspace);
assert.ok(match?.[1] !== undefined, "expected a stable workspace version in Cargo.toml");
export const version = match[1];
export const spec = `${name}@${version}`;
export const tarball = resolve("target/npm/client.tgz");

/** The SHA-512 integrity npm records for the packed bytes. */
export function integrity(): string {
  return `sha512-${createHash("sha512").update(readFileSync(tarball)).digest("base64")}`;
}

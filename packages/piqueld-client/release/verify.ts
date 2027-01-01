/** Run the public client tests outside the workspace against a tarball or exact npm version. */

import assert from "node:assert/strict";
import { execFileSync } from "node:child_process";
import { copyFileSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";

import workspace from "../../../package.json" with { type: "json" };
import { integrity, name, spec, version } from "./client.ts";

export function verify(source: string): void {
  const cwd = mkdtempSync(join(tmpdir(), "piqueld-consumer-"));
  const options = { cwd, stdio: "inherit" } as const;
  try {
    writeFileSync(join(cwd, "package.json"), JSON.stringify({ private: true, type: "module" }));
    copyFileSync("tsconfig.base.json", join(cwd, "tsconfig.json"));
    copyFileSync("tests/typescript/client.test.ts", join(cwd, "client.test.ts"));
    for (const file of ["paths.test.ts", "path-escaping.json"]) {
      copyFileSync(`packages/piqueld-client/test/${file}`, join(cwd, file));
    }
    const tools = workspace.devDependencies;
    execFileSync(
      "npm",
      [
        "install",
        "--no-audit",
        "--no-fund",
        "--ignore-scripts",
        "--prefer-online",
        source,
        `@types/node@${tools["@types/node"]}`,
        `typescript@${tools.typescript}`,
      ],
      options,
    );
    const lock: unknown = JSON.parse(readFileSync(join(cwd, "package-lock.json"), "utf8"));
    assert.partialDeepStrictEqual(lock, {
      packages: { [`node_modules/${name}`]: { version, integrity: integrity() } },
    });
    execFileSync(
      "node",
      [
        "node_modules/typescript/bin/tsc",
        "--types",
        "node",
        "--resolveJsonModule",
        "--allowImportingTsExtensions",
        "false",
      ],
      options,
    );
    execFileSync("node", ["--test", "client.test.ts", "paths.test.ts"], options);
  } finally {
    rmSync(cwd, { force: true, recursive: true });
  }
}

if (import.meta.main) verify(spec);

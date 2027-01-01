/** Build, pack and dry-run the stable client, retaining the tested tarball for publication. */

import assert from "node:assert/strict";
import { execFileSync } from "node:child_process";
import { copyFileSync, mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";

import { dependencies, integrity, name, tarball, type, version } from "./client.ts";
import { verify } from "./verify.ts";

const directory = "packages/piqueld-client";
const cwd = mkdtempSync(join(tmpdir(), "piqueld-client-"));
try {
  execFileSync(
    "node_modules/.bin/tsc",
    [
      "--project",
      directory,
      "--noEmit",
      "false",
      "--declaration",
      "--rewriteRelativeImportExtensions",
      "--outDir",
      cwd,
    ],
    { stdio: "inherit" },
  );
  const files = ["LICENSE", "README.md", "package.json"];
  for (const stem of ["client", "index", "paths", "generated/openapi", "generated/routes"]) {
    files.push(`${stem}.js`, `${stem}.d.ts`);
    const declaration = join(cwd, `${stem}.d.ts`);
    const text = readFileSync(declaration, "utf8");
    writeFileSync(declaration, text.replaceAll(/(from "\.\/.+?)\.ts"/g, '$1.js"'));
  }
  copyFileSync("LICENSE", join(cwd, "LICENSE"));
  copyFileSync(`${directory}/README.md`, join(cwd, "README.md"));
  const manifest = {
    name,
    version,
    type,
    description: "Typed HTTP client for the piqueld API",
    license: "Apache-2.0",
    repository: {
      type: "git",
      url: "git+https://github.com/sourceorigin-dev/piqueld.git",
      directory,
    },
    exports: { ".": { types: "./index.d.ts", import: "./index.js" } },
    dependencies,
  };
  writeFileSync(join(cwd, "package.json"), JSON.stringify(manifest, null, 2) + "\n");
  const file = execFileSync("npm", ["pack", "--ignore-scripts", "--silent"], {
    cwd,
    encoding: "utf8",
  }).trim();
  const packed = execFileSync("tar", ["-tzf", file], { cwd, encoding: "utf8" });
  assert.deepEqual(packed.trim().split("\n").sort(), files.map((path) => `package/${path}`).sort());
  mkdirSync("target/npm", { recursive: true });
  copyFileSync(join(cwd, file), tarball);
} finally {
  rmSync(cwd, { recursive: true, force: true });
}
verify(tarball);
execFileSync(
  "npm",
  ["publish", tarball, "--access", "public", "--ignore-scripts", "--dry-run", "--offline"],
  { stdio: "inherit" },
);
console.log(tarball, integrity());

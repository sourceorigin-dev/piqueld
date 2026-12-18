/**
 * Proves the workspace's ESLint configuration rejects what it promises to:
 * each fixture breaks exactly one rule, and linting it reports that rule.
 */

import assert from "node:assert/strict";
import { test } from "node:test";

import { ESLint } from "eslint";

const eslint = new ESLint({ cwd: new URL("../..", import.meta.url).pathname, ignore: false });

/** Lints the fixture `name` and returns the rules it breaks. */
async function brokenRules(name: string): Promise<(string | null)[]> {
  const [result] = await eslint.lintFiles([`tests/typescript/fixtures/${name}`]);
  assert.ok(result !== undefined, `no lint result for ${name}`);
  return result.messages.map((message) => message.ruleId);
}

void test("an unsafe assignment fails", async () => {
  assert.deepEqual(await brokenRules("unsafe-assignment.ts"), [
    "@typescript-eslint/no-unsafe-assignment",
  ]);
});

void test("a missing union case fails", async () => {
  assert.deepEqual(await brokenRules("missing-union-case.ts"), [
    "@typescript-eslint/switch-exhaustiveness-check",
  ]);
});

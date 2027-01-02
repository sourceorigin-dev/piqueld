/**
 * Proves the workspace's ESLint configuration rejects what it promises to:
 * each fixture breaks exactly one rule, and linting it reports that rule.
 */

import assert from "node:assert/strict";
import { test } from "node:test";

import { ESLint } from "eslint";

const eslint = new ESLint({ cwd: `${import.meta.dirname}/../..`, ignore: false });

/** Lints the fixture `name` and returns the rules it breaks. */
async function brokenRules(name: string): Promise<(string | null)[]> {
  const [result] = await eslint.lintFiles([`tests/typescript/fixtures/${name}`]);
  assert.ok(result !== undefined, `no lint result for ${name}`);
  return result.messages.map((message) => message.ruleId);
}

await test("an unsafe assignment fails", async () => {
  assert.deepEqual(await brokenRules("unsafe-assignment.ts"), [
    "@typescript-eslint/no-unsafe-assignment",
  ]);
});

await test("a missing union case fails", async () => {
  assert.deepEqual(await brokenRules("missing-union-case.ts"), [
    "@typescript-eslint/switch-exhaustiveness-check",
  ]);
});

/** Lint as a real mobile source file, including its type information and transport rules. */
async function mobile(code: string) {
  const [result] = await eslint.lintText(code, { filePath: "apps/piqueld-mobile/src/commands.ts" });
  assert.ok(result !== undefined);
  return result.messages;
}

const cases = [
  [
    "react-hooks/rules-of-hooks",
    "import {useState} from 'react'; export function useItem(flag: boolean) { if (flag) useState(0); }",
  ],
  [
    "react-hooks/exhaustive-deps",
    "import {useEffect} from 'react'; export function useItem(id: string) { useEffect(() => { console.log(id); }, []); }",
  ],
  [
    "@typescript-eslint/no-unused-vars",
    "export function name(id: string, label: string) { return label; }",
  ],
  [
    "@typescript-eslint/no-unsafe-type-assertion",
    "export function name(value: unknown) { return value as string; }",
  ],
  [
    "@typescript-eslint/strict-boolean-expressions",
    "export function present(value: string) { return value ? 1 : 0; }",
  ],
  [
    "@eslint-community/eslint-comments/require-description",
    "// eslint-disable-next-line eqeqeq\nexport function empty(value: unknown) { return value == null; }",
  ],
  ["@typescript-eslint/no-floating-promises", "void Promise.reject(new Error());"],
  [
    "@typescript-eslint/no-misused-promises",
    "export const handler: () => void = () => Promise.resolve();",
  ],
  ["no-restricted-globals", 'export const load = () => fetch("/api/v1/applications");'],
  ["no-restricted-globals", 'export const load = () => globalThis.fetch("/api/v1/applications");'],
  [
    "no-restricted-imports",
    'import { createClient as client } from "@piqueld/client"; export { client };',
  ],
  [
    "@typescript-eslint/no-restricted-imports",
    'import { daemon } from "./session.ts"; export { daemon };',
  ],
  ["no-restricted-syntax", 'export const options = { baseUrl: "https://other.example" };'],
  [
    "no-restricted-syntax",
    'export const options = { "fetch": () => Promise.resolve(new Response()) };',
  ],
] as const;

for (const [rule, code] of cases) {
  await test(`${rule} rejects ${code}`, async () => {
    const messages = await mobile(code);
    assert.deepEqual(
      messages.map(({ ruleId }) => ruleId),
      [rule],
      JSON.stringify(messages),
    );
  });
}

await test("a stale suppression fails even with a reason", async () => {
  const [message] = await mobile(
    "// eslint-disable-next-line eqeqeq -- Compare two values loosely.\nexport const equal = 1 === 1;",
  );
  assert.match(message?.message ?? "", /Unused eslint-disable directive/);
  assert.equal(message?.severity, 2);
});

await test("a profile client and a handled request pass", async () => {
  assert.deepEqual(
    await mobile(`
    import { settle, type Client } from "@piqueld/client";
    export function load(client: Client, signal: AbortSignal) {
      return settle(client.GET("/api/v1/system/readiness", { signal }));
    }
  `),
    [],
  );
});

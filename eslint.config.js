// @ts-check
/**
 * ESLint for the TypeScript workspace: typescript-eslint's strict and
 * stylistic type-checked rules, exhaustive switches, strict boolean
 * conditions, and suppressions that name their reason. `pnpm check` runs it
 * with `--max-warnings 0`. It lints only the workspace, as `.prettierignore`
 * formats only it.
 */

import js from "@eslint/js";
import comments from "@eslint-community/eslint-plugin-eslint-comments/configs";
import { defineConfig, globalIgnores } from "eslint/config";
import hooks from "eslint-plugin-react-hooks";
import tseslint from "typescript-eslint";

const mobile = "apps/piqueld-mobile";
const mobileSources = [`${mobile}/{src,modules}/**/*.{ts,tsx}`];
const transport = "Use the selected profile’s client through Profiles or useChange.";

export default defineConfig(
  globalIgnores([
    "*",
    "!eslint.config.js",
    "!packages/",
    "packages/piqueld-client/src/generated/",
    "!apps/",
    "apps/*",
    "!apps/piqueld-mobile/",
    "apps/piqueld-mobile/{ios,.expo,dist}/",
    "!tests/",
    "tests/*",
    "!tests/typescript/",
    "tests/typescript/fixtures/",
  ]),
  js.configs.recommended,
  tseslint.configs.strictTypeChecked,
  tseslint.configs.stylisticTypeChecked,
  comments.recommended,
  {
    plugins: { "react-hooks": { rules: hooks.rules } },
    linterOptions: {
      reportUnusedDisableDirectives: "error",
      reportUnusedInlineConfigs: "error",
    },
    languageOptions: {
      parserOptions: {
        projectService: true,
        tsconfigRootDir: import.meta.dirname,
      },
    },
    rules: {
      "react-hooks/rules-of-hooks": "error",
      "react-hooks/exhaustive-deps": "error",
      "@typescript-eslint/no-unsafe-type-assertion": "error",
      "@typescript-eslint/no-unused-vars": [
        "error",
        { args: "all", argsIgnorePattern: "^_+$", reportUsedIgnorePattern: true },
      ],
      "@typescript-eslint/no-floating-promises": ["error", { ignoreVoid: false }],
      "@eslint-community/eslint-comments/no-use": [
        "error",
        { allow: ["eslint-disable-next-line"] },
      ],
      eqeqeq: "error",
      "@eslint-community/eslint-comments/require-description": "error",
      "@typescript-eslint/ban-ts-comment": [
        "error",
        { "ts-expect-error": "allow-with-description", minimumDescriptionLength: 10 },
      ],
      "@typescript-eslint/strict-boolean-expressions": [
        "error",
        { allowString: false, allowNumber: false, allowNullableObject: false },
      ],
      "@typescript-eslint/switch-exhaustiveness-check": [
        "error",
        {
          allowDefaultCaseForExhaustiveSwitch: false,
          considerDefaultExhaustiveForUnions: false,
          requireDefaultForNonUnion: true,
        },
      ],
    },
  },
  {
    files: mobileSources,
    ignores: [`${mobile}/src/session.ts`],
    rules: {
      "no-restricted-globals": [
        "error",
        {
          globals: ["fetch", "XMLHttpRequest", "WebSocket", "EventSource"].map((name) => ({
            name,
            message: transport,
          })),
          checkGlobalObject: true,
        },
      ],
      "no-restricted-imports": [
        "error",
        {
          paths: [
            { name: "@piqueld/client", importNames: ["createClient"], message: transport },
            { name: "openapi-fetch", message: transport },
            { name: "expo/fetch", message: transport },
          ],
        },
      ],
      "no-restricted-syntax": [
        "error",
        {
          selector:
            "ObjectExpression > Property:is([key.name=/^(fetch|baseUrl)$/], [key.value=/^(fetch|baseUrl)$/])",
          message: transport,
        },
      ],
    },
  },
  {
    files: mobileSources,
    ignores: [`${mobile}/src/{profiles,signIn,health}.ts`],
    rules: {
      "@typescript-eslint/no-restricted-imports": [
        "error",
        {
          patterns: [
            {
              group: ["**/session", "**/session.ts"],
              importNames: ["daemon", "send"],
              message: transport,
            },
          ],
        },
      ],
    },
  },
);

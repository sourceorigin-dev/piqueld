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
import tseslint from "typescript-eslint";

export default defineConfig(
  globalIgnores([
    "*",
    "!eslint.config.js",
    "!packages/",
    "packages/piqueld-client/src/generated/",
    "!apps/",
    "apps/*",
    "!apps/piqueld-mobile/",
    "apps/piqueld-mobile/{android,ios,.expo,dist}/",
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
      eqeqeq: "error",
      "@eslint-community/eslint-comments/require-description": [
        "error",
        { ignore: ["eslint-enable"] },
      ],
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
);

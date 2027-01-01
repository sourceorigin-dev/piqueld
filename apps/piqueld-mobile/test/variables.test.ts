import assert from "node:assert/strict";
import { test } from "node:test";

import { fromText, toText } from "../src/variableText.ts";

await test("a variable keeps its type and value through its text", () => {
  for (const value of [true, 3, -1, "3", "true", "", " ", '"quoted"', "eu-west", "a\nb"])
    assert.equal(fromText(toText(value)), value);
  assert.equal(fromText("false"), false);
  assert.equal(fromText("42"), 42);
  assert.equal(fromText("1.5"), "1.5");
});

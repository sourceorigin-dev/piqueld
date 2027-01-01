import assert from "node:assert/strict";
import test from "node:test";

import { groups, rest } from "../src/releaseNotes.ts";

await test("release notes keep commands apart from text, and leave out pull requests", () => {
  const notes = {
    version: { number: "0.3.0" },
    changelog: ["feat: one (#1)"],
    sections: [
      {
        heading: "Highlights",
        changes: ["Safer updates: A failed update returns to: the old one."],
      },
      {
        heading: "Breaking changes and upgrading",
        changes: [
          "Run this once:\nsudo usermod docker piqueld\nOn Bazzite, run:\ngrep -q docker\nsudo tee group\nMembers of docker have root access.",
        ],
      },
      { changes: ["fix: two (#2)"] },
      { heading: "Other fixes · 8", changes: [] },
    ],
  };
  const [highlights, breaking, ...others] = groups(notes);
  assert.deepEqual(highlights?.changes, [
    {
      lead: "Safer updates",
      parts: [{ text: "A failed update returns to: the old one.", code: false }],
    },
  ]);
  assert.deepEqual(breaking?.changes[0]?.parts, [
    { text: "Run this once:", code: false },
    { text: "sudo usermod docker piqueld", code: true },
    { text: "On Bazzite, run:", code: false },
    { text: "grep -q docker\nsudo tee group", code: true },
    { text: "Members of docker have root access.", code: false },
  ]);
  assert.equal(breaking.breaking, true);
  assert.deepEqual(others, []);
  assert.equal(rest(notes), "8 other fixes");
});

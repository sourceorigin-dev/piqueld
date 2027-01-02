import assert from "node:assert/strict";
import { test } from "node:test";

import { installationCheck } from "../src/installationCheck.ts";

await test("heartbeat checks distinguish monitoring from readiness and show the last confirmation", () => {
  const message = "https://relay.example, last check-in 2027-01-02T00:00:00Z";
  const row = installationCheck({ id: "heartbeat", status: "pass", state: "ready", message });
  assert.deepEqual(row, {
    title: "Daemon heartbeat",
    detail: message,
    tone: "ok",
    value: "Active",
  });
  const warning = installationCheck({
    id: "heartbeat",
    status: "warn",
    state: "degraded",
    message,
    next_step: "Check outbound connectivity.",
  });
  assert.equal(warning.value, "Unconfirmed");
  assert.equal(warning.detail, message + "\nCheck outbound connectivity.");
  assert.equal(
    installationCheck({ id: "heartbeat", status: "skip", state: "disabled", message: "paused" })
      .detail,
    "paused",
  );
  assert.equal(
    installationCheck({ id: "docker", status: "pass", state: "ready", message: "ready" }).value,
    "Passed",
  );
});

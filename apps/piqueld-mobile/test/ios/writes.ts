import assert from "node:assert/strict";
import { randomUUID } from "node:crypto";

import { history } from "../../src/deployments.ts";
import { readInstallation } from "../../src/session.ts";
import type { Fixture } from "../fixture.ts";
import { githubDashboard } from "../github.ts";

/** Act as the second editor and inspect the server independently of the phone's cache. */
export async function writes(fixture: Fixture, action: string): Promise<string> {
  if (action === "github") {
    githubDashboard(fixture);
    return "ready";
  }
  const { admin } = fixture;
  const signal = AbortSignal.timeout(10000);
  const { applications } = await readInstallation(admin, "ada", signal);
  const app = applications.find((row) => row.id === "app-shared");
  const env = app?.environments.find((row) => row.name === "production");
  assert.ok(app !== undefined && env !== undefined);
  if (action === "concurrent") {
    const { data, error } = await admin.PUT(
      "/api/v1/applications/{id}/services/{service}/replicas",
      {
        params: {
          path: { id: app.id, service: "web" },
          query: { expected_generation: app.generation, deploy: false },
          header: { "Idempotency-Key": randomUUID() },
        },
        body: { value: 3 },
        signal,
      },
    );
    assert.ok(data !== undefined, JSON.stringify(error));
    return String(data.data.generation);
  }
  assert.equal(action, "state");
  const { data, error } = await admin.GET("/api/v1/applications/{id}", {
    params: { path: { id: app.id } },
    signal,
  });
  assert.ok(data !== undefined, JSON.stringify(error));
  const count = (await history(admin, signal, env.id)).items.length;
  const replicas = data.data.application.spec.services[0]?.replicas;
  return `replicas=${String(replicas)} deployments=${String(count)}`;
}

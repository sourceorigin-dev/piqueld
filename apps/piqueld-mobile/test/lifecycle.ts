import assert from "node:assert/strict";
import { setTimeout as delay } from "node:timers/promises";
import { settle } from "@piqueld/client";

import { submit } from "../src/commands.ts";
import { readInstallation } from "../src/session.ts";
import type { Fixture } from "./fixture.ts";

/** Wait for an observable transition, including closure at the HTTPS listener. */
export async function until(description: string, ready: () => boolean | Promise<boolean>) {
  const end = Date.now() + 15000;
  while (!(await ready())) {
    assert.ok(Date.now() < end, `Timed out waiting for ${description}`);
    await delay(50);
  }
}

/** Deploy the seeded service on the in-memory engine and wait for a running replica. */
export async function runningService(fixture: Fixture) {
  const client = fixture.admin;
  const signal = AbortSignal.timeout(30000);
  const current = await readInstallation(client, "ada", signal);
  const application = current.applications.find((app) => app.id === "app-shared");
  const environment = application?.environments.find((env) => env.name === "production");
  assert.ok(application !== undefined && environment !== undefined);
  const path = { id: environment.id };
  const result = await submit(
    client,
    current,
    { application, environment },
    "Deploy",
    crypto.randomUUID(),
    signal,
  );
  await until("a running web replica", async () => {
    const reply = await settle(
      client.GET("/api/v1/environments/{id}/detail", { params: { path }, signal }),
    );
    if (!reply.ok) throw new Error(JSON.stringify(reply.failure));
    return reply.data.data.observed.services.some(
      (service) => service.name === "web" && service.observed_replicas > 0,
    );
  });
  return { application, environment, deployment: result.operation_id };
}

export async function withdraw(fixture: Fixture) {
  const result = await settle(
    fixture.admin.POST("/api/v1/auth/manage", {
      body: { action: "set_grants", user_id: "ben", grants: [] },
    }),
  );
  if (!result.ok) throw new Error(JSON.stringify(result.failure));
}

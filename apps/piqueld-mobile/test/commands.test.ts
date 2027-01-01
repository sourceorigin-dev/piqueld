import assert from "node:assert/strict";
import { test } from "node:test";

import { submit } from "../src/commands.ts";
import { Profiles } from "../src/profiles.ts";
import { daemon } from "../src/session.ts";
import { sample, sampleDeployments } from "../src/sample.ts";

void test("a confirmed change rechecks the target and never retries a dropped reply", async () => {
  const [application] = sample.applications;
  assert.ok(application !== undefined);
  const [environment] = application.environments;
  assert.ok(environment !== undefined);
  const [latest] = sampleDeployments(environment);
  assert.ok(latest !== undefined);
  const target = {
    application,
    environment: { ...environment, latest_operation: latest.operation },
  };
  const account = { id: "1", username: "ada" };
  const items = new Map<string, string>();
  const writes: Request[] = [];
  let generation = application.generation;
  let scope = application.id;
  const profiles = new Profiles(
    {
      getItem: (key) => items.get(key) ?? null,
      setItem: (key, value) => {
        items.set(key, value);
      },
    },
    (request) => {
      if (request.method === "POST") {
        writes.push(request);
        return Promise.reject(new TypeError("disconnected"));
      }
      return Promise.resolve(
        Response.json(
          request.url.endsWith("/me")
            ? { user: account, grants: [{ permission: "apps:deploy", applications: [scope] }] }
            : {
                data: {
                  items: [{ ...application, generation, environments: [target.environment] }],
                },
              },
        ),
      );
    },
  );
  const profile = profiles.add({ origin: "https://one.example", token: "sample", account });
  const signal = new AbortController().signal;
  const stop = () =>
    profiles.change(profile, signal, (client, current) =>
      submit(client, current, target, "Stop", "request-1", signal),
    );
  generation++;
  await assert.rejects(stop(), /changed/);
  generation--;
  scope = "another-app";
  await assert.rejects(stop(), /apps:deploy/);
  scope = application.id;
  await assert.rejects(stop(), /may have started/);
  profiles.add({ origin: "https://two.example", token: "second", account });
  await assert.rejects(stop(), /Select this profile/);
  assert.equal(writes.length, 1);
  assert.equal(
    writes[0]?.url,
    `https://one.example/api/v1/environments/${environment.id}/stop?expected_generation=${String(generation)}`,
  );
  assert.equal(writes[0].headers.get("Idempotency-Key"), "request-1");
});

void test("restore sends the captured deployment ID and follows the new operation", async () => {
  const [application] = sample.applications;
  assert.ok(application !== undefined);
  const [environment] = application.environments;
  assert.ok(environment !== undefined);
  const accepted = { operation_id: "op-new", environment_id: environment.id, generation: 6 };
  let body: unknown;
  const client = daemon("https://one.example", async (request) => {
    assert.equal(new URL(request.url).pathname, `/api/v1/environments/${environment.id}/restore`);
    body = await request.json();
    return Response.json({ data: accepted }, { status: 202 });
  });
  const result = await submit(
    client,
    { applications: [application], grants: [{ permission: "apps:deploy" }] },
    { application, environment },
    { restore: "op-old" },
    "request-2",
    new AbortController().signal,
  );
  assert.deepEqual(body, { deployment: "op-old" });
  assert.deepEqual(result, accepted);
});

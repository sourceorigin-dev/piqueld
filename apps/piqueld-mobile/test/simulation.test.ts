import assert from "node:assert/strict";
import { test } from "node:test";

import { Profiles } from "../src/profiles.ts";
import { sample, sampleLogs } from "../src/sample.ts";
import { Simulation } from "../src/simulation.ts";

function search(visit: Simulation) {
  const application = visit.applications.find((app) => app.name === "search");
  const environment = application?.environments.find((env) => env.name === "production");
  assert.ok(application !== undefined && environment !== undefined);
  return { application, environment };
}

await test("a saved fix needs a deployment, preserves the failed revision and resets on a new visit", () => {
  const visit = new Simulation(() => undefined);
  const target = search(visit);
  const failure = visit.overview.problems.find(
    (item) => item.environment_id === target.environment.id,
  );
  assert.ok(failure !== undefined);
  assert.equal(visit.deployments(target.environment)[0]?.operation.id, failure.operation_id);
  const logs = () => sampleLogs(search(visit).environment, "All output", "indexer").items;
  assert.ok(
    logs().some((line) => line.stream === "stderr" && line.message.includes("/data is read-only")),
  );
  const mount = visit.manifest(target.application).services?.[0]?.mounts?.[0];
  assert.ok(mount?.read_only === true);
  assert.equal(
    visit.save(target.application, {
      service: "indexer",
      part: "mounts",
      body: { value: [{ ...mount, read_only: false }] },
    }),
    6,
  );
  assert.equal(search(visit).environment.status?.state, "failed");
  visit.run(search(visit), "Retry");
  assert.equal(search(visit).environment.status?.state, "failed");
  const { operation_id } = visit.run(search(visit), "Deploy");
  const { application, environment } = search(visit);
  const latest = visit.deployments(environment)[0];
  assert.equal(latest?.operation.id, operation_id);
  assert.equal(latest.operation.generation, 6);
  assert.equal(latest.steps?.at(-1)?.state, "succeeded");
  assert.equal(environment.status?.state, "ready");
  assert.equal(visit.overview.problem_count, 1);
  assert.equal(visit.overview.problems[0]?.application, "billing");
  assert.equal(visit.events[0]?.operation_id, operation_id);
  assert.equal(visit.runtime(environment).release, "release-6");
  assert.equal(visit.runtime(environment).observed.services[0]?.healthy_replicas, 3);
  assert.ok(logs().some((line) => line.message.includes("/health 200")));
  assert.equal(visit.writable(application, 5), false);
  assert.equal(
    visit.deployments(environment).find((item) => item.operation.id === failure.operation_id)
      ?.operation.state,
    "failed",
  );
  visit.pin(environment.id);
  visit.run(search(visit), "Stop");
  assert.deepEqual(visit.runtime(search(visit).environment).observed.services, []);
  visit.run(search(visit), "Start");
  assert.equal(search(visit).environment.run_state, "running");
  const reset = new Simulation(() => undefined);
  assert.deepEqual(search(reset), target);
  assert.deepEqual(reset.pins, []);
  assert.equal(reset.overview.problem_count, 2);
  assert.equal(reset.writable(target.application), false);
  assert.equal(
    reset.events.some((event) => event.operation_id === operation_id),
    false,
  );
});

await test("the sample hides saved logins and blocks stale reads, changes and local profile actions", async (t) => {
  const items = new Map<string, string>();
  const getItem = t.mock.fn((key: string) => items.get(key) ?? null);
  const setItem = t.mock.fn((key: string, value: string) => {
    items.set(key, value);
  });
  const network = t.mock.fn(() => Promise.reject(new Error("Unexpected request")));
  t.mock.method(globalThis, "fetch", network);
  const profiles = new Profiles({ getItem, setItem }, network);
  const login = {
    origin: "https://private.example",
    account: { id: "1", username: "private" },
    token: "fake-private-token",
  };
  const saved = profiles.add(login);
  const before = new Map(items);
  const privateData = profiles.read(saved, "installation", () => Promise.resolve("private data"));
  await profiles.queries.query(privateData);
  getItem.mock.resetCalls();
  setItem.mock.resetCalls();
  const first = profiles.enterSample();
  const exit = profiles.enterSample();
  first();
  assert.deepEqual(profiles.list(), []);
  assert.equal(profiles.queries.getQueryData(privateData.queryKey), undefined);
  await assert.rejects(profiles.queries.query(privateData), /Select this profile/);
  await assert.rejects(profiles.queries.query(profiles.liveness(saved)), /Select this profile/);
  await assert.rejects(
    profiles.change(saved, new AbortController().signal, network),
    /Select this profile/,
  );
  profiles.select(saved);
  profiles.rename(saved, "renamed");
  profiles.end(saved, true);
  profiles.restore();
  assert.throws(() => {
    profiles.togglePin(saved, "app-search-production");
  }, /Select this profile/);
  assert.throws(() => profiles.add(login), /Close Sample/);
  const visit = new Simulation(() => undefined);
  const target = search(visit);
  visit.save(target.application, { service: "indexer", part: "replicas", body: { value: 2 } });
  visit.run(search(visit), "Deploy");
  assert.equal(search(visit).environment.status?.state, "failed");
  assert.deepEqual(profiles.list(), []);
  assert.equal(getItem.mock.callCount(), 0);
  assert.equal(setItem.mock.callCount(), 0);
  assert.equal(network.mock.callCount(), 0);
  assert.deepEqual(items, before);
  exit();
  assert.deepEqual(profiles.list(), [saved]);
  assert.equal(sample.applications.find((app) => app.name === "search")?.generation, 5);
});

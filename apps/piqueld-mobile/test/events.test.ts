import assert from "node:assert/strict";
import { test } from "node:test";

import { canReadEvents, eventHistory, matchesEvent } from "../src/eventHistory.ts";
import { Profiles, type Profile } from "../src/profiles.ts";
import { sample } from "../src/sample.ts";
import { daemon, PermissionDenied } from "../src/session.ts";

const application = "app-storefront";
const signal = new AbortController().signal;

await test("application history pages across environments and previews before searching older events", async () => {
  const preview = {
    id: 1,
    application_id: application,
    environment_id: "preview-cart",
    message: "Checkout failed",
    kind: "operation_failed",
    created_at_ms: 1,
    error_code: "service_failed",
  };
  const events = Array.from({ length: 100 }, (_, index) => {
    const id = 101 - index;
    const owner = index % 2 === 0 ? application : "app-billing";
    return {
      id,
      application_id: owner,
      environment_id: owner + (index % 4 === 0 ? "-production" : "-staging"),
      kind: "operation_started",
      created_at_ms: id,
    };
  });
  const retained = [...events, preview];
  const client = daemon("https://one.example", (request) => {
    const { pathname, searchParams } = new URL(request.url);
    assert.equal(pathname, "/api/v1/events");
    assert.equal(searchParams.get("descending"), "true");
    assert.equal(searchParams.get("application_id"), application);
    assert.equal(searchParams.has("environment_id"), false);
    const cursor = Number(searchParams.get("cursor") ?? Infinity);
    const matching = retained.filter(
      (event) =>
        event.application_id === searchParams.get("application_id") &&
        event.id < cursor &&
        (searchParams.get("errors_only") !== "true" || "error_code" in event),
    );
    const items = matching.slice(0, Number(searchParams.get("limit")));
    const next_cursor = matching.length > items.length ? String(items.at(-1)?.id) : null;
    return Promise.resolve(Response.json({ data: { items, next_cursor } }));
  });
  const history = eventHistory({ application }, "Everything");
  const first = await history.load(client, signal);
  assert.equal(first.items.length, 50);
  assert.deepEqual(
    new Set(first.items.map((row) => row.environment_id)),
    new Set(["app-storefront-production", "app-storefront-staging"]),
  );
  assert.ok(!first.items.some((event) => matchesEvent(sample, event, "checkout")));
  assert.equal(first.next, "3");
  const older = await history.load(client, signal, first.next);
  assert.deepEqual(
    older.items.filter((event) => matchesEvent(sample, event, "checkout")),
    [preview],
  );
  assert.equal(older.next, null);
  assert.notEqual(
    history.resource,
    eventHistory({ application: "app-billing" }, "Everything").resource,
  );
  const failures = eventHistory({ application }, "Failures");
  assert.notEqual(failures.resource, history.resource);
  assert.deepEqual(await failures.load(client, signal), older);
});

await test("overlapping application and event IDs stay with the selected profile and its grants", async () => {
  const storage = new Map<string, string>();
  const profiles = new Profiles(
    {
      getItem: (key) => storage.get(key) ?? null,
      setItem: (key, value) => {
        storage.set(key, value);
      },
    },
    (request) => {
      const { origin } = new URL(request.url);
      assert.equal(
        request.headers.get("Authorization"),
        origin === "https://one.example" ? "Bearer one" : "Bearer two",
      );
      const event = {
        id: 1,
        application_id: application,
        created_at_ms: 1,
        kind: "diagnostic",
        message: origin,
      };
      return Promise.resolve(Response.json({ data: { items: [event] } }));
    },
  );
  const account = { id: "1", username: "ada" };
  const one = profiles.add({ origin: "https://one.example", account, token: "one" });
  const two = profiles.add({ origin: "https://two.example", account, token: "two" });
  const { resource, load } = eventHistory({ application }, "Everything");
  const read = async (profile: Profile) =>
    (await profiles.queries.infiniteQuery(profiles.pages(profile, resource, load))).pages[0]
      ?.items[0];
  assert.equal((await read(two))?.message, two.origin);
  profiles.select(one);
  assert.equal((await read(one))?.message, one.origin);
  await assert.rejects(read(two), /Select this profile/);
  const view = {
    ...one,
    applications: sample.applications,
    grants: [{ permission: "events:read" as const, applications: [application] }],
  };
  assert.ok(canReadEvents(view, application));
  assert.ok(!canReadEvents(view, "app-billing"));
  assert.ok(!canReadEvents({ ...view, grants: [] }, application));
});

await test("a scoped read refuses unrelated events and reports withdrawn access", async () => {
  const history = eventHistory({ application }, "Everything");
  const client = daemon("https://one.example", (request) =>
    Promise.resolve(
      new URL(request.url).searchParams.has("cursor")
        ? Response.json(
            { code: "permission_denied", message: "Denied", request_id: "1" },
            { status: 403 },
          )
        : Response.json({ data: { items: [{ application_id: "app-billing" }] } }),
    ),
  );
  await assert.rejects(history.load(client, signal), /unexpected events/);
  await assert.rejects(history.load(client, signal, "older"), PermissionDenied);
});

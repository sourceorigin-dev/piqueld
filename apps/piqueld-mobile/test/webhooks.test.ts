import assert from "node:assert/strict";
import { once } from "node:events";
import { createServer } from "node:http";
import { test } from "node:test";

import { Profiles } from "../src/profiles.ts";
import { daemon, type Installation } from "../src/session.ts";
import {
  changeWebhook,
  deliveries,
  destinationDraft,
  destinationRequest,
  destinations,
  webhookAccess,
  type Delivery,
} from "../src/webhooks.ts";

const signal = new AbortController().signal;
const manager: Installation = {
  applications: [],
  grants: [{ permission: "notifications:manage" }],
};
const reader: Installation = { applications: [], grants: [{ permission: "system:read" }] };
const operator: Installation = {
  applications: [],
  grants: [{ permission: "system:read" }, { permission: "system:operate" }],
};

await test("editing a webhook keeps the URL write-only and preserves the selected applications and messages", async (t) => {
  const received: string[] = [];
  const receiver = createServer((request, response) => {
    received.push(request.url ?? "");
    response.writeHead(received.length === 1 ? 204 : 410).end();
  });
  receiver.listen(0, "127.0.0.1");
  await once(receiver, "listening");
  t.after(() => receiver.close());
  const address = receiver.address();
  assert.ok(address !== null && typeof address !== "string");
  const url = `http://127.0.0.1:${String(address.port)}/synthetic-credential`;
  const name = "ops";
  const path = "/api/v1/notifications/destinations";
  let saved: object | undefined;
  let denied = false;
  const bodies: unknown[] = [];
  const client = daemon("https://one.example", async (request) => {
    const { pathname } = new URL(request.url);
    if (pathname === path)
      return Response.json({ data: saved === undefined ? [] : [{ ...saved, url }] });
    if (pathname === `${path}/ops/test` && request.method === "POST") {
      if (denied)
        return Response.json(
          { code: "permission_denied", message: `Test denied for ${url}`, request_id: "1" },
          { status: 403 },
        );
      const result = await fetch(url, { method: "POST", redirect: "error", body: "test" });
      return Response.json({
        data: result.ok ? { delivered: true } : { delivered: false, error: `HTTP 410 from ${url}` },
      });
    }
    assert.equal(pathname, `${path}/ops`);
    if (request.method === "DELETE") {
      saved = undefined;
      return Response.json({ data: true });
    }
    assert.equal(request.method, "PUT");
    const body: unknown = await request.json();
    assert.ok(typeof body === "object" && body !== null && "settings" in body);
    bodies.push(body);
    saved = { name, settings: body.settings, created_at_ms: 1, updated_at_ms: bodies.length };
    return Response.json({ data: saved });
  });
  assert.deepEqual(webhookAccess(manager), {
    list: true,
    manage: true,
    history: false,
    retry: false,
  });
  const draft = destinationDraft();
  const body = destinationRequest(draft, url);
  assert.equal(body.settings.kind, "discord");
  assert.equal(Object.keys(body.settings.categories).length, 11);
  assert.equal(body.settings.categories.deployment_succeeded, undefined);
  await changeWebhook(client, manager, { type: "save", name, body, previous: undefined }, signal);
  assert.deepEqual(bodies[0], body);
  assert.equal(body.url, url);
  const [previous] = await destinations(client, signal);
  assert.ok(previous !== undefined);
  assert.ok(!JSON.stringify(previous).includes("synthetic-credential"));
  const edited = destinationDraft(previous.settings);
  edited.kind = "json";
  edited.all = false;
  edited.applications = ["app-1"];
  edited.previews = true;
  for (const rule of edited.rules) {
    rule.checked = rule.category === "security";
    rule.message = "  page someone  ";
  }
  await changeWebhook(
    client,
    manager,
    { type: "save", name, previous, body: destinationRequest(edited, " ") },
    signal,
  );
  assert.deepEqual(bodies[1], {
    settings: {
      kind: "json",
      enabled: true,
      applications: { only: ["app-1"] },
      previews: true,
      categories: { security: { message: "page someone" } },
    },
  });
  const [destination] = await destinations(client, signal);
  assert.ok(destination !== undefined);
  assert.deepEqual(destinationRequest(destinationDraft(destination.settings), ""), bodies[1]);
  await assert.rejects(
    changeWebhook(client, manager, { type: "delete", destination: previous }, signal),
    /changed/,
  );
  const send = (current: Installation) =>
    changeWebhook(client, current, { type: "test", destination }, signal);
  await assert.rejects(send(reader), /notifications:manage/);
  await send(manager);
  await assert.rejects(send(manager), { message: "HTTP 410 from [redacted]" });
  denied = true;
  await assert.rejects(send(manager), { message: "Test denied for [redacted]" });
  assert.deepEqual(received, ["/synthetic-credential", "/synthetic-credential"]);
  edited.kind = "slack";
  edited.enabled = false;
  await changeWebhook(
    client,
    manager,
    { type: "save", name, previous: destination, body: destinationRequest(edited, "") },
    signal,
  );
  const [slack] = await destinations(client, signal);
  assert.ok(slack !== undefined);
  assert.equal(slack.settings.kind, "slack");
  assert.equal(slack.settings.enabled, false);
  assert.equal(slack.settings.categories.security?.message, "page someone");
  await changeWebhook(client, manager, { type: "delete", destination: slack }, signal);
  assert.deepEqual(await destinations(client, signal), []);
});

await test("a lost retry reply refreshes the right profile without posting twice", async () => {
  const delivery: Delivery = {
    id: "delivery-1",
    event_id: 1,
    destination: "ops",
    state: "failed",
    category: "security",
    last_error: "HTTP 410 from https://example.invalid/credential",
    attempts: 1,
    next_attempt_ms: 0,
    created_at_ms: 0,
    updated_at_ms: 0,
  };
  const account = { id: "1", username: "ada" };
  const storage = new Map<string, string>();
  let current = reader;
  const writes: string[] = [];
  const profiles = new Profiles(
    {
      getItem: (key) => storage.get(key) ?? null,
      setItem: (key, value) => {
        storage.set(key, value);
      },
    },
    (request) => {
      const { origin, pathname, searchParams } = new URL(request.url);
      if (request.method === "POST") {
        writes.push(request.url);
        delivery.state = "pending";
        return Promise.reject(new TypeError("disconnected"));
      }
      if (pathname.endsWith("/me"))
        return Promise.resolve(Response.json({ user: account, grants: current.grants }));
      if (pathname.endsWith("/applications"))
        return Promise.resolve(Response.json({ data: { items: [] } }));
      assert.equal(pathname, "/api/v1/notifications/deliveries");
      const older = searchParams.get("cursor") === "a/b+";
      return Promise.resolve(
        Response.json({
          data: older
            ? { items: [{ ...delivery, id: "older" }] }
            : {
                items: [
                  { ...delivery, destination: origin === "https://one.example" ? "ops" : "other" },
                ],
                next_cursor: "a/b+",
              },
        }),
      );
    },
  );
  const first = profiles.add({ origin: "https://one.example", account, token: "one" });
  const second = profiles.add({ origin: "https://two.example", account, token: "two" });
  const read = (profile: typeof first) =>
    profiles.queries.query(profiles.read(profile, "history", deliveries));
  profiles.select(first);
  const page = await read(first);
  const [failed] = page.items;
  assert.ok(failed !== undefined);
  assert.equal(failed.last_error, "HTTP 410 from [redacted]");
  const older = await profiles.queries.query(
    profiles.read(first, "older", (client, abort) =>
      deliveries(client, abort, page.next ?? undefined),
    ),
  );
  assert.equal(older.items[0]?.id, "older");
  const retry = () =>
    profiles.change(first, signal, (client, installation) =>
      changeWebhook(client, installation, { type: "retry", delivery: failed }, signal),
    );
  await assert.rejects(retry(), /system:operate/);
  current = { applications: [], grants: [{ permission: "system:operate" }] };
  assert.equal(webhookAccess(current).list, false);
  await assert.rejects(retry(), /system:read/);
  current = operator;
  profiles.select(second);
  assert.equal((await read(second)).items[0]?.destination, "other");
  await assert.rejects(retry());
  assert.deepEqual(writes, []);
  profiles.select(first);
  assert.equal((await read(first)).items[0]?.state, "failed");
  await assert.rejects(retry(), /Check delivery history/);
  assert.equal((await read(first)).items[0]?.state, "pending");
  assert.deepEqual(writes, [
    "https://one.example/api/v1/notifications/deliveries/delivery-1/retry",
  ]);
});

import assert from "node:assert/strict";
import { randomUUID } from "node:crypto";
import { join } from "node:path";
import { DatabaseSync } from "node:sqlite";
import { test, type TestContext } from "node:test";

import { settle } from "@piqueld/client";

import { createApplication } from "../src/commands.ts";
import { Profiles, type Profile } from "../src/profiles.ts";
import { Unreachable } from "../src/session.ts";
import { SignIn } from "../src/signIn.ts";
import { Fixture, MemoryStorage, waitForStep } from "./fixture.ts";

async function start(t: TestContext, version: "current" | "0.3.0" = "current") {
  const fixture = await Fixture.start({ name: version === "current" ? "alpha" : "beta", version });
  t.after(() => fixture.close());
  return fixture;
}

function read(profiles: Profiles, profile: Profile) {
  return profiles.queries.query({ ...profiles.query(profile), staleTime: 0 });
}

async function logins(fixture: Fixture) {
  const result = await settle(fixture.admin.GET("/api/v1/auth/directory"));
  assert.ok(result.ok);
  return result.data.credentials.filter((credential) => credential.name === "piqueld-mobile");
}

await test("approval requires the dashboard origin, a mobile-capable daemon and a live request", async (t) => {
  const fixture = await start(t);
  const profiles = new Profiles(new MemoryStorage());
  t.after(async () => {
    await SignIn.current?.cancel();
  });
  const save = profiles.add.bind(profiles);
  const wrongOrigin = fixture.origin.replace("localhost", "127.0.0.1");
  const mismatch = await waitForStep(SignIn.begin(wrongOrigin, save), "ended");
  assert.ok(mismatch.ended.kind === "failed");
  assert.match(mismatch.ended.message, /address doesn't match/);

  const legacy = SignIn.begin(fixture.origin, save, (request, init) => {
    if (request.url.endsWith("/auth/device/start"))
      return fetch(new Request(request, { body: "{}" }), init);
    return fetch(request, init);
  });
  const unsupported = await waitForStep(legacy, "ended");
  assert.ok(unsupported.ended.kind === "failed");
  assert.match(unsupported.ended.message, /too old/);

  const cancelled = SignIn.begin(fixture.origin, save);
  const { link } = await waitForStep(cancelled, "waiting");
  await cancelled.cancel();
  await assert.rejects(fixture.approve(link, "ada"), /invalid or expired/);
  assert.deepEqual(cancelled.state, { step: "ended", ended: { kind: "cancelled" } });

  const expiring = SignIn.begin(fixture.origin, save);
  const { expiresAt } = await waitForStep(expiring, "waiting");
  t.mock.timers.enable({ apis: ["Date"], now: expiresAt });
  expiring.wake();
  t.mock.timers.reset();
  assert.deepEqual(expiring.state, { step: "ended", ended: { kind: "expired" } });
  assert.deepEqual(profiles.list(), []);
  assert.deepEqual(await logins(fixture), []);
});

await test("current and v0.3.0 keep overlapping accounts and applications isolated across switches, revocation and expiry", async (t) => {
  const first = await start(t);
  const second = await start(t, "0.3.0");
  const storage = new MemoryStorage();
  const profiles = new Profiles(storage);
  const admin = await first.signIn(profiles, "ada");
  const reader = await first.signIn(profiles, "ben");
  const other = await second.signIn(profiles, "ben");
  assert.notEqual(other.id, reader.id);
  assert.deepEqual(
    (await read(profiles, other)).applications.map(({ id, name }) => [id, name]),
    [["app-shared", "beta-shared"]],
  );

  profiles.select(admin);
  assert.equal(profiles.queries.getQueryData(profiles.query(other).queryKey), undefined);
  const all = await read(profiles, admin);
  assert.deepEqual(all.applications.map(({ name }) => name).sort(), [
    "alpha-private",
    "alpha-shared",
  ]);
  profiles.select(reader);
  assert.equal(profiles.queries.getQueryData(profiles.query(admin).queryKey), undefined);
  const restored = new Profiles(storage);
  assert.equal(restored.list()?.[0]?.id, reader.id);
  const visible = await read(restored, reader);
  assert.deepEqual(
    visible.applications.map(({ id, name }) => [id, name]),
    [["app-shared", "alpha-shared"]],
  );
  assert.ok(visible.grants.some(({ permission }) => permission === "apps:read"));
  assert.ok(!visible.grants.some(({ permission }) => permission === "admin"));
  const denied = await restored.queries.query(
    restored.read(reader, "private", (client, signal) =>
      settle(
        client.GET("/api/v1/applications/{id}", {
          params: { path: { id: "app-private" } },
          signal,
        }),
      ),
    ),
  );
  assert.ok(!denied.ok && denied.failure.kind === "api" && denied.failure.status === 404);

  const settings = await restored.queries.query(
    restored.read(reader, "settings", (client, signal) =>
      settle(client.GET("/api/v1/system/settings", { signal })),
    ),
  );
  assert.ok(!settings.ok && settings.failure.kind === "denied");

  const credential = (await logins(first)).find(({ user_id }) => user_id === "ben");
  assert.ok(credential !== undefined);
  const revoked = await settle(
    first.admin.POST("/api/v1/auth/manage", {
      body: { action: "revoke_credential", id: credential.id, cascade: true },
    }),
  );
  assert.ok(revoked.ok);
  await assert.rejects(read(restored, reader));
  assert.equal(restored.list()?.[0]?.signedIn, false);
  assert.equal(storage.getItem(reader.id), "");
  assert.equal(restored.queries.getQueryData(restored.query(reader).queryKey), undefined);
  restored.select(other);
  assert.equal((await read(restored, other)).applications[0]?.name, "beta-shared");

  const store = new DatabaseSync(join(second.directory, "db"));
  try {
    const changed = store
      .prepare(
        "UPDATE auth_credentials SET expires_at = 1 WHERE name = 'piqueld-mobile' AND user_id = 'ben'",
      )
      .run();
    assert.equal(changed.changes, 1);
  } finally {
    store.close();
  }
  await assert.rejects(read(restored, other));
  assert.equal(restored.list()?.[0]?.signedIn, false);
  assert.equal(storage.getItem(other.id), "");
  restored.select(admin);
  assert.equal((await read(restored, admin)).applications.length, 2);
});

await test("a disconnect preserves the login and a lost create reply survives restart exactly once", async (t) => {
  const fixture = await start(t);
  const profiles = new Profiles(new MemoryStorage());
  const admin = await fixture.signIn(profiles, "ada");
  fixture.disconnect();
  await assert.rejects(read(profiles, admin), Unreachable);
  assert.equal(profiles.list()?.[0]?.signedIn, true);
  fixture.connect();

  const key = randomUUID();
  const create = () => {
    const signal = AbortSignal.timeout(15000);
    return profiles.change(admin, signal, (client, current) =>
      createApplication(client, current, "receipts", key, signal),
    );
  };
  fixture.dropResponse("POST", "/api/v1/applications");
  await assert.rejects(create(), Unreachable);
  await fixture.restart();
  const receipts = async () =>
    (await read(profiles, admin)).applications
      .filter(({ name }) => name === "receipts")
      .map(({ id }) => id);
  const saved = await receipts();
  assert.equal(saved.length, 1);
  assert.equal(await create(), saved[0]);
  assert.deepEqual(await receipts(), saved);
});

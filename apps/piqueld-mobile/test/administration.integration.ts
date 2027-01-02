import assert from "node:assert/strict";
import { randomUUID } from "node:crypto";
import { join } from "node:path";
import { DatabaseSync } from "node:sqlite";
import { test } from "node:test";

import { saveGrants, saveSetting, settings, type Recipient } from "../src/administration.ts";
import { configure, permitted } from "../src/commands.ts";
import { activeRun, perform, updates } from "../src/maintenance.ts";
import { Profiles } from "../src/profiles.ts";
import { ConfirmationRequired, PermissionDenied, Unreachable } from "../src/session.ts";
import { SignIn } from "../src/signIn.ts";
import { MemoryStorage, waitForStep } from "./fixture.ts";
import { writer } from "./writer.ts";
import { githubDashboard } from "./github.ts";

await test("settings are checked before saving and persist through update and rollback", async (t) => {
  const { fixture, profiles, profile, writes } = await writer(t, { PIQUELD_MOBILE_UPDATER: "1" });
  const { signal } = t;
  const read = async () => {
    const setting = (await settings(fixture.admin, signal)).find(
      (item) => item.key === "retention.event_days",
    );
    assert.ok(setting !== undefined);
    return setting;
  };
  const initial = await read();
  const save = (setting: typeof initial, value?: number) =>
    profiles.change(profile, signal, (client, current) =>
      saveSetting(client, current, setting, value, signal),
    );
  const saved = await save(initial, 120);
  assert.equal((await read()).value, 120);
  await assert.rejects(save(initial, 180), /setting changed/i);
  const status = () => profiles.change(profile, signal, (client) => updates(client, signal));
  const original = await status();
  assert.ok(original.available && original.latest !== undefined && original.latest !== null);
  const update = () =>
    profiles.change(profile, signal, (client) => perform(client, signal, original, "Update"));
  const path = "/api/v1/system/updates/apply";
  fixture.dropResponse("POST", path);
  await assert.rejects(update(), Unreachable);
  const pending = activeRun(await status());
  assert.equal(pending?.action, "update");
  assert.equal(pending.version, original.latest.version.number);
  await assert.rejects(update(), /changed/);
  assert.equal(writes.filter((url) => url === path).length, 1);
  await fixture.restart();
  const installed = await status();
  assert.equal(installed.current.number, original.latest.version.number);
  assert.equal(installed.previous, original.current.number);
  assert.equal(installed.run?.state, "succeeded");
  assert.equal(activeRun(installed), undefined);
  assert.equal((await read()).value, 120);
  const rollback = await profiles.change(profile, signal, (client) =>
    perform(client, signal, installed, "Roll back"),
  );
  assert.equal(activeRun(rollback)?.action, "rollback");
  await fixture.restart();
  const reverted = await status();
  assert.equal(reverted.current.number, original.current.number);
  assert.equal(reverted.run?.action, "rollback");
  assert.equal(reverted.run.state, "succeeded");
  assert.equal((await read()).value, 120);
  await save(saved);
  assert.equal((await read()).value, initial.default);
});

await test("cancelling, expiring and approving a passkey prompt never replay a grant change", async (t) => {
  const { fixture, profile, profiles, writes } = await writer(t);
  const { signal } = t;
  const reader = new Profiles(new MemoryStorage());
  const ben = await fixture.signIn(reader, "ben");
  const read = () => reader.change(ben, signal, (_, current) => Promise.resolve(current));
  const initial = await read();
  const [app] = initial.applications;
  assert.ok(app !== undefined && initial.grants !== undefined);
  const recipient: Recipient = {
    kind: "account",
    id: ben.account.id,
    label: ben.account.username,
    grants: initial.grants,
  };
  const grants: Recipient["grants"] = [
    ...initial.grants,
    { permission: "apps:write", applications: [app.id] },
    { permission: "settings:manage" },
  ];
  const grant = () =>
    profiles.change(profile, signal, (client) => saveGrants(client, recipient, grants, signal));
  const edit = () =>
    reader.change(ben, signal, (client, current) =>
      configure(
        client,
        current,
        app,
        { part: "volumes", body: { value: [{ name: "data" }] } },
        randomUUID(),
        signal,
      ),
    );
  await assert.rejects(edit(), /apps:write/);
  await assert.rejects(
    reader.change(ben, signal, (client) => updates(client, signal)),
    PermissionDenied,
  );
  const store = new DatabaseSync(join(fixture.directory, "db"));
  try {
    assert.equal(
      store
        .prepare(
          "UPDATE auth_credentials SET authenticated_at = 1 WHERE user_id = 'ada' AND name = 'piqueld-mobile'",
        )
        .run().changes,
      1,
    );
  } finally {
    store.close();
  }
  await assert.rejects(grant(), ConfirmationRequired);
  const attempts = () => writes.filter((url) => url === "/api/v1/auth/manage").length;
  t.after(async () => {
    await SignIn.current?.cancel();
  });
  for (const outcome of ["cancelled", "expired", "approved"]) {
    const attempt = SignIn.confirm({ profiles, profile, action: "set_grants" });
    const { link, expiresAt } = await waitForStep(attempt, "waiting");
    if (outcome === "approved") {
      await fixture.approve(link, "ada");
      await waitForStep(attempt, "signed_in");
    } else if (outcome === "cancelled") {
      await attempt.cancel();
      await assert.rejects(fixture.approve(link, "ada"), /invalid or expired/);
    } else {
      t.mock.timers.enable({ apis: ["Date"], now: expiresAt });
      attempt.wake();
      t.mock.timers.reset();
    }
    attempt.wake();
    if (outcome !== "approved")
      assert.deepEqual(attempt.state, { step: "ended", ended: { kind: outcome } });
    assert.equal(attempts(), 1);
    assert.equal(permitted(await read(), app.id, "apps:write"), false);
  }
  await grant();
  assert.equal(attempts(), 2);
  assert.equal(permitted(await read(), app.id, "apps:write"), true);
  assert.equal(await edit(), app.generation + 1);
  await profiles.change(profile, signal, (client) =>
    saveGrants(client, { ...recipient, grants }, [], signal),
  );
  assert.deepEqual((await read()).applications, []);
  await assert.rejects(edit(), /apps:write/);
});

await test("the dashboard exchanges a GitHub App code locally and the mobile login sees the connection", async (t) => {
  const { fixture, profile, profiles } = await writer(t);
  const read = () =>
    profiles.change(profile, t.signal, async (client) => {
      const { data, error } = await client.GET("/api/v1/github");
      assert.ok(data !== undefined, JSON.stringify(error));
      return data.data.app;
    });
  assert.equal((await read()) ?? null, null);
  githubDashboard(fixture);
  const url = fixture.origin + "/dashboard/settings?tab=connections";
  assert.match(await (await fetch(url)).text(), /Create test app/);
  const response = await fetch(url, { method: "POST", headers: { Origin: fixture.origin } });
  assert.equal(response.status, 200, await response.text());
  assert.equal((await read())?.slug, "mobile-test");
  const { data, error } = await fixture.admin.DELETE("/api/v1/github/app");
  assert.ok(data !== undefined, JSON.stringify(error));
  assert.equal((await read()) ?? null, null);
});

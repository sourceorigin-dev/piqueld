import assert from "node:assert/strict";
import { test } from "node:test";
import { setImmediate as settled } from "node:timers/promises";

import { QueryObserver } from "@tanstack/react-query";

import { Profiles, type Profile } from "../src/profiles.ts";
import { ResourceUnavailable, type Login, type Transport } from "../src/session.ts";

const ada = { id: "1", username: "ada" };
const first = { origin: "https://one.example", account: ada, token: "one-ada" };
const second = { origin: "https://two.example", account: ada, token: "two-ada" };
const other = { origin: first.origin, account: { id: "2", username: "ben" }, token: "one-ben" };

/** Two daemons with the same application ID, but different views per credential. */
class Phone {
  readonly items = new Map<string, string>();
  readonly sessions = new Map<string, Login>();
  readonly logouts: string[] = [];
  readonly misdirected: string[] = [];
  offline = false;
  restricted = false;
  rejectToken: string | undefined;
  delay: { token: string; wait: Promise<void> } | undefined;
  delayedSignal: AbortSignal | null | undefined;

  readonly fetch: Transport = async (request, init) => {
    const { origin, pathname } = new URL(request.url);
    const token = request.headers.get("Authorization")?.slice("Bearer ".length) ?? "";
    const login = this.sessions.get(token);
    if (login === undefined)
      return Response.json(
        { code: "authentication_required", message: "Expired", request_id: "1" },
        { status: 401 },
      );
    if (origin !== login.origin || init.credentials !== "omit" || init.redirect !== "error")
      this.misdirected.push(pathname);
    if (this.offline) throw new TypeError("offline");
    switch (pathname) {
      case "/api/v1/auth/me":
        return Response.json({ user: login.account });
      case "/api/v1/applications":
        if (this.restricted) return Response.json({ data: { items: [] } });
        if (this.delay?.token === token) {
          this.delayedSignal = init.signal;
          await this.delay.wait;
        }
        return Response.json({
          data: { items: [{ id: "shared", name: `${origin}/${login.account.username}` }] },
        });
      case "/api/v1/auth/logout":
        this.logouts.push(token);
        this.sessions.delete(token);
        return Response.json({});
      default:
        throw new Error("unexpected request");
    }
  };

  launch(): Profiles {
    return new Profiles(
      {
        getItem: (key) => this.items.get(key) ?? null,
        setItem: (key, value) => {
          if (value === this.rejectToken) throw new Error("Keychain write failed");
          this.items.set(key, value);
        },
      },
      this.fetch,
    );
  }

  signIn(profiles: Profiles, login: Login, expected?: Profile): Profile {
    this.sessions.set(login.token, login);
    return profiles.add(login, expected);
  }
}

function selected(profiles: Profiles): Profile {
  const profile = profiles.list()?.[0];
  assert.ok(profile !== undefined);
  return profile;
}

function read(profiles: Profiles) {
  return profiles.queries.query(profiles.query(selected(profiles)));
}

await test("a deployment denial refreshes the open screen even after earlier application reads", async () => {
  const phone = new Phone();
  const profiles = phone.launch();
  const profile = phone.signIn(profiles, first);
  await read(profiles);
  const screen = new QueryObserver(profiles.queries, profiles.query(profile));
  const leave = screen.subscribe(() => undefined);
  await settled();
  assert.equal(screen.getCurrentResult().data?.applications.length, 1);
  const deployment = profiles.read(profile, "deployment", () => {
    phone.restricted = true;
    return Promise.reject(new ResourceUnavailable());
  });
  await assert.rejects(profiles.queries.query(deployment), ResourceUnavailable);
  await settled();
  const refreshed = screen.getCurrentResult();
  leave();
  assert.deepEqual(refreshed.data?.applications, []);
  assert.ok(refreshed.isFetchedAfterMount && !refreshed.isFetching);
});

await test("switching cancels a late read, isolates overlapping IDs and restores the last account", async () => {
  const phone = new Phone();
  const profiles = phone.launch();
  const a = phone.signIn(profiles, first);
  const b = phone.signIn(profiles, second);
  const c = phone.signIn(profiles, other);
  const late = Promise.withResolvers<undefined>();
  phone.delay = { token: first.token, wait: late.promise };
  profiles.select(a);
  const cancelled = assert.rejects(read(profiles));
  await settled();
  assert.equal(phone.delayedSignal?.aborted, false);
  profiles.select(b);
  assert.equal(phone.delayedSignal.aborted, true);
  assert.equal((await read(profiles)).applications[0]?.name, "https://two.example/ada");
  profiles.select(c);
  assert.equal((await read(profiles)).applications[0]?.name, "https://one.example/ben");
  late.resolve(undefined);
  await cancelled;
  await settled();
  assert.equal(profiles.queries.getQueryData(profiles.query(a).queryKey), undefined);
  assert.equal(selected(profiles).id, c.id);
  profiles.rename(c, "Work");
  const restored = phone.launch();
  assert.equal(restored.list()?.length, 3);
  assert.equal(selected(restored).name, "Work");
  assert.equal((await read(restored)).applications[0]?.name, "https://one.example/ben");
  assert.deepEqual(phone.misdirected, []);
  for (const { token } of phone.sessions.values()) {
    assert.ok(!JSON.stringify(restored.list()).includes(token));
    assert.ok(
      !JSON.stringify(
        restored.queries
          .getQueryCache()
          .getAll()
          .map((q) => [q.queryKey, q.state]),
      ).includes(token),
    );
  }
});

await test("revocation, reapproval and replacement affect only the chosen account", async () => {
  const phone = new Phone();
  const profiles = phone.launch();
  const b = phone.signIn(profiles, second);
  const c = phone.signIn(profiles, other);
  const a = phone.signIn(profiles, first);
  phone.sessions.delete(first.token);
  profiles.select(a);
  await assert.rejects(read(profiles));
  profiles.rename(a, "Home");
  const expired = selected(profiles);
  assert.equal(expired.signedIn, false);
  assert.equal(phone.items.get(expired.id), "");
  assert.throws(() => phone.signIn(profiles, { ...other, token: "wrong-account" }, expired));
  const renewed = phone.signIn(profiles, { ...first, token: "renewal" }, expired);
  assert.equal(renewed.name, "Home");
  await read(profiles);
  const oldQuery = profiles.query(renewed);
  const replacement = phone.signIn(profiles, { ...first, token: "replacement" });
  assert.equal(profiles.queries.getQueryData(oldQuery.queryKey), undefined);
  assert.notDeepEqual(profiles.query(replacement).queryKey, oldQuery.queryKey);
  profiles.end(renewed, true);
  assert.equal(selected(profiles), replacement);
  profiles.end(replacement, false);
  await settled();
  assert.equal(selected(phone.launch()).signedIn, false);
  assert.deepEqual(phone.logouts, ["wrong-account", "renewal", "replacement"]);
  assert.equal(profiles.queries.getQueryCache().getAll().length, 0);
  for (const profile of [b, c]) {
    profiles.select(profile);
    assert.equal(
      (await read(profiles)).applications[0]?.name,
      `${profile.origin}/${profile.account.username}`,
    );
  }
  assert.deepEqual(phone.misdirected, []);
});

await test("offline removal forgets the credential and reports unconfirmed revocation", async () => {
  const phone = new Phone();
  const profiles = phone.launch();
  const profile = phone.signIn(profiles, first);
  const warnings: string[] = [];
  profiles.onUnconfirmed = ({ origin }) => warnings.push(origin);
  phone.offline = true;
  profiles.end(profile, true);
  await settled();
  assert.deepEqual(warnings, [first.origin]);
  assert.deepEqual(phone.launch().list(), []);
  assert.equal(phone.sessions.has(first.token), true);
  assert.ok(![...phone.items.values()].includes(first.token));
  assert.equal(profiles.queries.getQueryCache().getAll().length, 0);
});

await test("a failed keychain write revokes the new login and preserves the previous selection", async () => {
  const phone = new Phone();
  const profiles = phone.launch();
  phone.signIn(profiles, first);
  const selectedBefore = phone.signIn(profiles, second);
  const failed = { ...first, token: "failed" };
  phone.rejectToken = failed.token;
  assert.throws(() => phone.signIn(profiles, failed), /Keychain write failed/);
  await settled();
  assert.deepEqual(phone.logouts, ["failed"]);
  assert.ok(phone.sessions.has(first.token));
  const restored = phone.launch();
  assert.deepEqual(selected(restored), selectedBefore);
  assert.equal((await read(restored)).applications[0]?.name, "https://two.example/ada");
});

await test("environment pins follow the account through reapproval, not another login on the same daemon", () => {
  const phone = new Phone();
  const profiles = phone.launch();
  const one = phone.signIn(profiles, first);
  profiles.togglePin(one, "env-billing");
  phone.signIn(profiles, other);
  assert.equal(selected(profiles).pins, undefined);
  assert.throws(() => {
    profiles.togglePin(one, "env-other");
  }, /Select this profile/);
  const restored = phone.launch();
  const renewed = phone.signIn(restored, { ...first, token: "renewed" });
  assert.deepEqual(renewed.pins, ["env-billing"]);
  restored.togglePin(renewed, "env-billing");
  assert.deepEqual(selected(phone.launch()).pins, []);
});

import assert from "node:assert/strict";
import { test } from "node:test";
import { setImmediate as settled } from "node:timers/promises";

import { QueryObserver } from "@tanstack/react-query";

import { Superseded, Unanswered } from "../src/alerts.ts";
import { isRecord } from "../src/json.ts";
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
  /** The push token each session's alerts go to. */
  readonly alerts = new Map<string, string>();
  /** Holds back answers about alerts, once made. */
  alertsRead: Promise<undefined> | undefined;
  /** Holds back the next change to alerts, before it is made. */
  alertsChange: Promise<true> | undefined;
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
      case "/api/v1/auth/phone-alerts/test":
        this.alerts.delete(token);
        return Response.json({ available: true, profile: null });
      case "/api/v1/auth/phone-alerts": {
        if (request.method !== "GET") {
          const change = this.alertsChange;
          this.alertsChange = undefined;
          await change;
        }
        if (request.method === "PUT") {
          const body: unknown = await request.json();
          assert.ok(isRecord(body) && typeof body.token === "string");
          if (body.profile === undefined || this.alerts.has(token))
            this.alerts.set(token, body.token);
        }
        if (request.method === "DELETE") this.alerts.delete(token);
        const profile = this.alerts.has(token) ? `key-${token}` : null;
        if (request.method === "GET") await this.alertsRead;
        return Response.json({ available: true, profile });
      }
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

await test("alerts are the user's choice per profile, follow the phone's token and open that profile", async () => {
  const phone = new Phone();
  const profiles = phone.launch();
  let allowed = false;
  let answer = false;
  let token = "old";
  const iphone = {
    allowed: (ask: boolean) => {
      if (ask) allowed = answer;
      return Promise.resolve(allowed);
    },
    device: () =>
      token === ""
        ? Promise.reject(new Error("Apple didn’t answer"))
        : Promise.resolve({ platform: "apns" as const, token }),
  };
  const open = (profile: Profile) => {
    profiles.select(profile);
    return profiles.queries.query(profiles.alerts(selected(profiles), iphone));
  };
  const a = phone.signIn(profiles, first);
  const b = phone.signIn(profiles, second);
  await assert.rejects(profiles.changeAlerts(b, iphone, "allow"), /iOS Settings/);
  answer = true;
  await profiles.changeAlerts(b, iphone, "allow");
  token = "new";
  assert.equal((await open(a)).key, undefined);
  assert.deepEqual([...phone.alerts], [[second.token, "old"]]);
  assert.equal((await open(b)).key, "key-two-ada");
  assert.deepEqual([...phone.alerts], [[second.token, "new"]]);
  token = "";
  const unrefreshed = await open(b);
  assert.deepEqual([unrefreshed.key, unrefreshed.problem], ["key-two-ada", "Apple didn’t answer"]);

  const restored = phone.launch();
  assert.equal(restored.alerted("key-two-ada")?.id, b.id);
  assert.equal(restored.alerted("key-one-ada"), undefined);
  token = "newer";
  const device = iphone.device;
  iphone.device = () => {
    phone.alerts.clear();
    return device();
  };
  const ended = await open(b);
  assert.deepEqual([ended.key, ended.stopped], [undefined, "key-two-ada"]);
  assert.deepEqual([...phone.alerts], [], "what the daemon turned off meanwhile stays off");
  assert.equal((await open(b)).stopped, "key-two-ada", "until the user saw it");
  profiles.acknowledgeStopped("key-two-ada");
  assert.equal((await open(b)).stopped, undefined);
  assert.equal(phone.launch().alerted("key-two-ada"), undefined);
  iphone.device = device;
  phone.alerts.set(second.token, "elsewhere");
  const elsewhere = await open(b);
  assert.deepEqual([elsewhere.key, elsewhere.unconfirmed], [undefined, true]);
  assert.deepEqual([...phone.alerts], [[second.token, "elsewhere"]], "only the user turns them on");
  await profiles.changeAlerts(selected(profiles), iphone, "allow");
  assert.equal(phone.launch().alerted("key-two-ada")?.id, b.id);
  profiles.end(selected(profiles), false);
  assert.equal(phone.launch().alerted("key-two-ada"), undefined);
  assert.deepEqual(phone.misdirected, []);
});

await test("a late read neither undoes turning alerts on nor restores them after signing out", async () => {
  const phone = new Phone();
  const profiles = phone.launch();
  const profile = phone.signIn(profiles, first);
  const reads: Promise<unknown>[] = [];
  const iphone = {
    allowed: (ask: boolean) => Promise.resolve(ask),
    device: async () => {
      read();
      await settled();
      return { platform: "apns" as const, token: "token" };
    },
  };
  const read = () => {
    const query = profiles.queries.query(profiles.alerts(profile, iphone));
    reads.push(query.catch(() => undefined));
  };
  for (const act of [
    () => profiles.changeAlerts(profile, iphone, "allow"),
    async () => {
      read();
      await settled();
      profiles.end(profile, false);
    },
  ]) {
    const late = Promise.withResolvers<undefined>();
    phone.alertsRead = late.promise;
    await act();
    const before = phone.launch().alerted("key-one-ada")?.id;
    late.resolve(undefined);
    await Promise.all(reads);
    assert.equal(phone.launch().alerted("key-one-ada")?.id, before);
  }
  assert.equal(phone.launch().alerted("key-one-ada"), undefined);
});

await test("the last change to alerts, or signing out, wins over one still waiting", async () => {
  for (const sent of [false, true])
    for (const last of ["stop", "allow", "sign out"] as const) {
      const phone = new Phone();
      const profiles = phone.launch();
      const profile = phone.signIn(profiles, first);
      const iphone = {
        allowed: () => Promise.resolve(true),
        device: () => Promise.resolve({ platform: "apns" as const, token: "token" }),
      };
      const ready = Promise.withResolvers<true>();
      if (sent) phone.alertsChange = ready.promise;
      const slow = sent ? iphone : { ...iphone, allowed: () => ready.promise };
      const waiting = profiles.changeAlerts(profile, slow, last === "allow" ? "stop" : "allow");
      const givenUp = assert.rejects(waiting, Superseded);
      await settled();
      let done: Promise<unknown> = Promise.resolve();
      if (last === "sign out") profiles.end(profile, false);
      else done = profiles.changeAlerts(profile, iphone, last);
      await settled();
      ready.resolve(true);
      await Promise.all([givenUp, done]);
      const on = phone.sessions.has(first.token) && phone.alerts.has(first.token);
      assert.equal(on, last === "allow", `${last}, ${sent ? "sent" : "asking iOS"}`);
      assert.equal(phone.launch().alerted("key-one-ada") !== undefined, last === "allow");
    }
});

await test("alerts whose answer was lost show as unconfirmed, until the next answer or login", async () => {
  const phone = new Phone();
  const profiles = phone.launch();
  const profile = phone.signIn(profiles, first);
  const iphone = {
    allowed: () => Promise.resolve(true),
    device: () => Promise.resolve({ platform: "apns" as const, token: "token" }),
  };
  const lose = async () => {
    const lost = Promise.withResolvers<true>();
    phone.alertsChange = lost.promise;
    const change = assert.rejects(profiles.changeAlerts(profile, iphone, "allow"), Unanswered);
    await settled();
    profiles.select(profile);
    const late = Promise.withResolvers<undefined>();
    phone.alertsRead = late.promise;
    const screen = new QueryObserver(profiles.queries, profiles.alerts(profile, iphone));
    const leave = screen.subscribe(() => undefined);
    await settled();
    phone.alertsRead = undefined;
    lost.reject(new TypeError("disconnected"));
    await change;
    late.resolve(undefined);
    await settled();
    leave();
    return screen.getCurrentResult().data?.unconfirmed;
  };
  const readIn = (app: Profiles) => app.queries.query(app.alerts(selected(app), iphone));
  const read = async (of: Profile) =>
    (await profiles.queries.query(profiles.alerts(of, iphone))).unconfirmed;
  assert.equal(await lose(), true);
  await profiles.changeAlerts(profile, iphone, "stop");
  assert.equal(await read(profile), undefined);
  assert.equal(await lose(), true);
  const again = phone.signIn(profiles, { ...first, token: "again" });
  assert.equal(await read(again), undefined);

  const held = Promise.withResolvers<true>();
  phone.alertsChange = held.promise;
  const allow = profiles.changeAlerts(again, iphone, "allow");
  await settled();
  assert.equal((await readIn(phone.launch())).unconfirmed, true, "still turning on");
  held.resolve(true);
  await allow;

  const asked = [Promise.withResolvers<boolean>(), Promise.withResolvers<boolean>()];
  const waiting = asked.map(({ promise }) => promise);
  iphone.allowed = () => waiting.shift() ?? Promise.resolve(true);
  const cut = Promise.withResolvers<never>();
  phone.alertsChange = cut.promise;
  const stop = assert.rejects(profiles.changeAlerts(again, iphone, "stop"), Unanswered);
  await settled();
  const late = profiles.queries.query(profiles.alerts(again, iphone));
  await settled();
  asked[0]?.resolve(true);
  await settled();
  phone.alerts.clear();
  asked[1]?.resolve(true);
  for (const off of [await late, await readIn(phone.launch())])
    assert.deepEqual([off.key, off.stopped], [undefined, undefined], "the user turned them off");
  cut.reject(new TypeError("disconnected"));
  await stop;

  const down = Promise.withResolvers<never>();
  phone.alertsChange = phone.alertsRead = down.promise;
  const change = assert.rejects(profiles.changeAlerts(again, iphone, "allow"), Unanswered);
  await settled();
  down.reject(new TypeError("disconnected"));
  await change;
  await settled();
  const reopened = new QueryObserver(profiles.queries, profiles.alerts(again, iphone));
  assert.equal(reopened.getCurrentResult().data?.unconfirmed, true, "also while it is down");
});

await test("alerts the daemon ended are kept until the user saw it, which undoes no later change", async () => {
  const phone = new Phone();
  const profiles = phone.launch();
  const profile = phone.signIn(profiles, first);
  const iphone = {
    allowed: () => Promise.resolve(true),
    device: () => Promise.resolve({ platform: "apns" as const, token: "token" }),
  };
  await profiles.changeAlerts(profile, iphone, "allow");
  const { stopped } = await profiles.changeAlerts(profile, iphone, "test");
  assert.equal(stopped, "key-one-ada");
  phone.alertsRead = Promise.reject(new TypeError("disconnected"));
  await assert.rejects(profiles.queries.query(profiles.alerts(profile, iphone)));
  profiles.acknowledgeStopped(stopped);
  assert.equal(phone.launch().alerted(stopped)?.id, profile.id, "an error hid it");
  phone.alertsRead = undefined;
  await profiles.queries.query(profiles.alerts(profile, iphone));

  const sent = Promise.withResolvers<true>();
  phone.alertsChange = sent.promise;
  const allow = profiles.changeAlerts(profile, iphone, "allow");
  await settled();
  profiles.acknowledgeStopped(stopped);
  const { data } = new QueryObserver(
    profiles.queries,
    profiles.alerts(profile, iphone),
  ).getCurrentResult();
  assert.equal(data?.unconfirmed, true);
  assert.equal(selected(phone.launch()).pendingAlerts, "allow");
  sent.resolve(true);
  await allow;
  profiles.acknowledgeStopped("an earlier key");
  assert.equal(phone.launch().alerted("key-one-ada")?.id, profile.id);
});

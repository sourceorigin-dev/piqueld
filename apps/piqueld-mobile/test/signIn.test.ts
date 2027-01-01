/**
 * The sign-in against a fake daemon, on mocked timers: it refuses another
 * daemon's address, polls only the daemon it started with at the daemon's
 * interval, backs off on `slow_down`, verifies the session it collects, and
 * signs out a session that arrives after it was cancelled.
 */

import assert from "node:assert/strict";
import { afterEach, beforeEach, mock, test } from "node:test";
import { setImmediate as settled } from "node:timers/promises";

import { redirectSystemPath } from "../src/app/+native-intent.ts";
import { Profiles } from "../src/profiles.ts";
import type { Transport } from "../src/session.ts";
import { RETURN_URI, SignIn } from "../src/signIn.ts";

function begin(origin: string, fetch: Transport): SignIn {
  const profiles = new Profiles({ getItem: () => null, setItem: () => undefined }, fetch);
  return SignIn.begin(origin, (login) => profiles.add(login), fetch);
}

const origin = "https://piqueld.example.ts.net:8443";
const user = { id: "user_1", username: "ada", display_name: "" };

/** A fake daemon at `origin` whose polls answer `polls` in turn, recording requests. */
class Daemon {
  readonly requests: { path: string; at: number; authorization: string | null; body: unknown }[] =
    [];
  readonly #polls: (() => Response | Promise<Response>)[];
  publicUrl = origin;
  client: string | null = "mobile";
  link = `${origin}/dashboard/auth#device=WDJB-MJHT`;
  account = user;

  constructor(polls: (() => Response | Promise<Response>)[]) {
    this.#polls = polls;
  }

  /** The paths of the requests received, in order. */
  get paths(): string[] {
    return this.requests.map(({ path }) => path);
  }

  fetch = async (request: Request): Promise<Response> => {
    const url = new URL(request.url);
    assert.equal(url.origin, origin);
    const text = await request.text();
    this.requests.push({
      path: url.pathname,
      at: Date.now(),
      authorization: request.headers.get("Authorization"),
      body: text === "" ? undefined : JSON.parse(text),
    });
    switch (url.pathname) {
      case "/api/v1/auth/status":
        return Response.json({ initialized: true, public_url: this.publicUrl });
      case "/api/v1/applications":
        return Response.json({ data: { items: [] } });
      case "/api/v1/auth/device/confirm":
      case "/api/v1/auth/device/start":
        return Response.json({
          ...(url.pathname.endsWith("/confirm")
            ? { confirms: { login: "piqueld-mobile", action: "set_grants" } }
            : {}),
          device_code: "device-secret",
          user_code: "WDJB-MJHT",
          verification_uri: `${origin}/dashboard/auth#device`,
          verification_uri_complete: this.link,
          expires_in: 600,
          interval: 5,
          requester: "100.64.0.7",
          ...(this.client === null ? {} : { client: this.client }),
        });
      case "/api/v1/auth/device/poll": {
        const answer = this.#polls.shift();
        assert.ok(answer !== undefined, "polled more often than expected");
        return answer();
      }
      case "/api/v1/auth/device/cancel":
      case "/api/v1/auth/logout":
        return Response.json({});
      case "/api/v1/auth/me":
        return Response.json({
          user: this.account,
          grants: [{ permission: "apps:read" }],
          scoped: false,
        });
      default:
        throw new Error(`unexpected request to ${url.pathname}`);
    }
  };
}

const pending = (): Response => Response.json({ status: "authorization_pending" });
const complete = (): Response => Response.json({ status: "complete", token: "secret", user });

/** Where `signIn` stands, without narrowing its `state` for later reads. */
function step(signIn: SignIn): string {
  return signIn.state.step;
}

/** Advances the clock by `ms`, then lets the requests it set off answer. */
async function elapse(ms: number): Promise<void> {
  mock.timers.tick(ms);
  await settled();
}

beforeEach(() => {
  mock.timers.enable({ apis: ["setTimeout", "Date"], now: 0 });
});

afterEach(() => {
  mock.timers.reset();
});

await test("an address keeps its port and loses its path; http and credentials are refused", () => {
  assert.deepEqual(SignIn.origin(" piqueld.example.ts.net:8443/dashboard/ "), {
    ok: true,
    origin,
  });
  assert.equal(SignIn.origin("http://piqueld.example.ts.net").ok, false);
  assert.equal(SignIn.origin("https://ada:pw@piqueld.example.ts.net").ok, false);
});

await test("a daemon whose dashboard is elsewhere, or that predates mobile sign-in, is refused", async () => {
  const elsewhere = new Daemon([]);
  elsewhere.publicUrl = "https://piqueld.example.ts.net";
  const moved = begin(origin, elsewhere.fetch);
  await settled();
  assert.equal(moved.state.step, "ended");
  assert.deepEqual(elsewhere.paths, ["/api/v1/auth/status"]);

  const old = new Daemon([]);
  old.client = null;
  const outdated = begin(origin, old.fetch);
  await settled();
  assert.equal(outdated.state.step, "ended");
  assert.deepEqual(old.paths, [
    "/api/v1/auth/status",
    "/api/v1/auth/device/start",
    "/api/v1/auth/device/cancel",
  ]);
});

await test("polls at the interval, slows down when told, and verifies the session", async () => {
  const daemon = new Daemon([
    pending,
    () => Response.json({ status: "slow_down" }),
    pending,
    complete,
  ]);
  const signIn = begin(origin, daemon.fetch);
  await settled();
  assert.equal(step(signIn), "waiting");
  assert.equal(SignIn.current, signIn);
  assert.deepEqual(daemon.requests[1]?.body, { client: "mobile" });
  const path = `${RETURN_URI}?token=ignored&origin=https://elsewhere.example#denied`;
  assert.equal(redirectSystemPath({ path, initial: false }), null);
  assert.equal(redirectSystemPath({ path, initial: false }), null);
  await elapse(5_000);
  await elapse(5_000);
  await elapse(9_999);
  assert.equal(daemon.paths.filter((path) => path.endsWith("/poll")).length, 2);
  await elapse(1);
  await elapse(10_000);
  const polls = daemon.requests.filter(({ path }) => path.endsWith("/poll"));
  assert.deepEqual(
    polls.map(({ at }) => at),
    [5_000, 10_000, 20_000, 30_000],
  );
  assert.deepEqual(polls[0]?.body, { device_code: "device-secret" });
  const { state } = signIn;
  assert.ok(state.step === "signed_in");
  assert.equal(state.profile.origin, origin);
  assert.equal(state.profile.account.id, "user_1");
  const me = daemon.requests.find(({ path }) => path === "/api/v1/auth/me");
  assert.equal(me?.authorization, "Bearer secret");
  assert.equal(SignIn.current, undefined);
  assert.equal(redirectSystemPath({ path, initial: false }), null);
  assert.equal(redirectSystemPath({ path, initial: true }), "/");
});

await test("a denial or an expiry ends the sign-in", async () => {
  const denied = begin(origin, new Daemon([() => Response.json({ status: "denied" })]).fetch);
  await settled();
  await elapse(5_000);
  assert.deepEqual(denied.state, { step: "ended", ended: { kind: "denied" } });

  const daemon = new Daemon([]);
  const expired = begin(origin, daemon.fetch);
  await settled();
  await elapse(600_000);
  assert.deepEqual(expired.state, { step: "ended", ended: { kind: "expired" } });
});

await test("a session collected after cancelling is signed out", async () => {
  const answer = Promise.withResolvers<Response>();
  const daemon = new Daemon([() => answer.promise]);
  const signIn = begin(origin, daemon.fetch);
  await settled();
  mock.timers.setTime(8_000);
  signIn.wake();
  signIn.wake();
  await settled();
  assert.equal(daemon.paths.at(-1), "/api/v1/auth/device/poll");
  await signIn.cancel();
  assert.deepEqual(signIn.state, { step: "ended", ended: { kind: "cancelled" } });
  answer.resolve(complete());
  await settled();
  assert.deepEqual(daemon.paths.slice(-3), [
    "/api/v1/auth/device/poll",
    "/api/v1/auth/device/cancel",
    "/api/v1/auth/logout",
  ]);
  assert.equal(daemon.requests.at(-1)?.authorization, "Bearer secret");
  await elapse(60_000);
  assert.equal(daemon.paths.filter((path) => path.endsWith("/poll")).length, 1);
});

await test("the approval link must open this dashboard with the displayed code", async () => {
  for (const link of [
    "https://elsewhere.example/dashboard/auth#device=WDJB-MJHT",
    `${origin}/dashboard/auth#device=AAAA-BBBB`,
    `${origin}/dashboard/auth?other=1#device=WDJB-MJHT`,
  ]) {
    const daemon = new Daemon([]);
    daemon.link = link;
    const signIn = begin(origin, daemon.fetch);
    await settled();
    assert.equal(step(signIn), "ended");
    assert.equal(daemon.paths.at(-1), "/api/v1/auth/device/cancel");
  }
});

await test("a network failure retries on schedule without redirects or cookies", async () => {
  const daemon = new Daemon([
    () => {
      throw new TypeError("offline");
    },
    complete,
  ]);
  const options: RequestInit[] = [];
  const signIn = begin(origin, (request, init) => {
    options.push(init);
    return daemon.fetch(request);
  });
  await settled();
  await elapse(5_000);
  assert.ok(signIn.state.step === "waiting" && signIn.state.unreachable);
  signIn.wake();
  await elapse(4_999);
  assert.equal(daemon.paths.length, 3);
  await elapse(1);
  assert.equal(step(signIn), "signed_in");
  for (const init of options) {
    assert.equal(init.redirect, "error");
    assert.equal(init.credentials, "omit");
  }
});

await test("leaving while start is in flight cancels the request as soon as its code arrives", async () => {
  const daemon = new Daemon([]);
  const release = Promise.withResolvers<undefined>();
  const signIn = begin(origin, async (request, init) => {
    const response = await daemon.fetch(request);
    if (request.url.endsWith("/start")) {
      await release.promise;
      init.signal?.throwIfAborted();
    }
    return response;
  });
  await settled();
  await signIn.cancel();
  release.resolve(undefined);
  await settled();
  assert.equal(daemon.paths.at(-1), "/api/v1/auth/device/cancel");
  assert.deepEqual(signIn.state, { step: "ended", ended: { kind: "cancelled" } });
});

await test("expiry ends a stalled poll and discards a late session", async () => {
  const answer = Promise.withResolvers<Response>();
  const daemon = new Daemon([() => answer.promise]);
  const signIn = begin(origin, daemon.fetch);
  await settled();
  await elapse(5_000);
  await elapse(595_000);
  assert.deepEqual(signIn.state, { step: "ended", ended: { kind: "expired" } });
  answer.resolve(complete());
  await settled();
  assert.equal(daemon.paths.at(-1), "/api/v1/auth/logout");
  assert.equal(step(signIn), "ended");
});

await test("a session for another account is signed out before reading any installation data", async () => {
  const daemon = new Daemon([complete]);
  daemon.account = { ...user, id: "another" };
  const signIn = begin(origin, daemon.fetch);
  await settled();
  await elapse(5_000);
  assert.equal(step(signIn), "ended");
  assert.deepEqual(daemon.paths.slice(3), ["/api/v1/auth/me", "/api/v1/auth/logout"]);
});

await test("passkey confirmation keeps the same mobile login and requires its account and action", async () => {
  const daemon = new Daemon([
    () => Response.json({ status: "complete", user }),
    () => Response.json({ status: "complete", user: { ...user, id: "another" } }),
  ]);
  const storage = new Map<string, string>();
  const profiles = new Profiles(
    {
      getItem: (key) => storage.get(key) ?? null,
      setItem: (key, value) => {
        storage.set(key, value);
      },
    },
    daemon.fetch,
  );
  const profile = profiles.add({ origin, account: user, token: "existing" });
  const before = new Map(storage);
  const request = { profile, profiles, action: "set_grants" } as const;
  const attempt = SignIn.confirm(request, daemon.fetch);
  await settled();
  assert.equal(step(attempt), "waiting");
  const start = daemon.requests.find((item) => item.path.endsWith("/confirm"));
  assert.deepEqual(start?.body, { client: "mobile", action: "set_grants" });
  assert.equal(start.authorization, "Bearer existing");
  await elapse(5000);
  assert.equal(step(attempt), "signed_in");
  assert.equal(daemon.requests.at(-1)?.authorization, null);
  const wrong = SignIn.confirm(request, daemon.fetch);
  await settled();
  await elapse(5000);
  assert.equal(step(wrong), "ended");
  const mismatch = SignIn.confirm({ ...request, action: "set_agent_grants" }, daemon.fetch);
  await settled();
  assert.equal(step(mismatch), "ended");
  assert.equal(daemon.paths.at(-1), "/api/v1/auth/device/cancel");
  assert.deepEqual(storage, before);
});

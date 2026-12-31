/**
 * The sign-in against a fake daemon, on mocked timers: it refuses another
 * daemon's address, polls only the daemon it started with at the daemon's
 * interval, backs off on `slow_down`, verifies the session it collects, and
 * signs out a session that arrives after it was cancelled.
 */

import assert from "node:assert/strict";
import { afterEach, beforeEach, mock, test } from "node:test";

import { SignIn } from "../src/signIn.ts";

const origin = "https://piqueld.example.ts.net:8443";
const user = { id: "user_1", username: "ada", display_name: "" };

/** A fake daemon at `origin` whose polls answer `polls` in turn, recording requests. */
class Daemon {
  readonly requests: { path: string; at: number; authorization: string | null; body: unknown }[] =
    [];
  readonly #polls: (() => Response | Promise<Response>)[];
  readonly #publicUrl: string;
  readonly #client: string | null;

  /** `client` is what the start response echoes; `null` leaves it out, as older daemons do. */
  constructor(
    polls: (() => Response | Promise<Response>)[],
    { publicUrl = origin, client = "mobile" }: { publicUrl?: string; client?: string | null } = {},
  ) {
    this.#polls = polls;
    this.#publicUrl = publicUrl;
    this.#client = client;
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
        return Response.json({ initialized: true, public_url: this.#publicUrl });
      case "/api/v1/auth/device/start":
        return Response.json({
          device_code: "device-secret",
          user_code: "WDJB-MJHT",
          verification_uri: `${origin}/dashboard/auth#device`,
          verification_uri_complete: `${origin}/dashboard/auth#device=WDJB-MJHT`,
          expires_in: 600,
          interval: 5,
          requester: "100.64.0.7",
          ...(this.#client === null ? {} : { client: this.#client }),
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
        return Response.json({ user, grants: {}, scoped: false });
      case "/api/v1/overview":
        return Response.json({ data: { problem_count: 0 } });
      case "/api/v1/applications":
        return Response.json({ data: { items: [], next_cursor: null } });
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

/** Lets the requests in flight answer. */
async function settled(): Promise<void> {
  for (let round = 0; round < 20; round += 1) {
    await new Promise((resolve) => setImmediate(resolve));
  }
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

void test("an address keeps its port and loses its path; http and credentials are refused", () => {
  assert.deepEqual(SignIn.origin(" piqueld.example.ts.net:8443/dashboard/ "), {
    ok: true,
    origin,
  });
  assert.equal(SignIn.origin("http://piqueld.example.ts.net").ok, false);
  assert.equal(SignIn.origin("https://ada:pw@piqueld.example.ts.net").ok, false);
});

void test("a daemon whose dashboard is elsewhere, or that predates mobile sign-in, is refused", async () => {
  const elsewhere = new Daemon([], { publicUrl: "https://piqueld.example.ts.net" });
  const moved = SignIn.begin(origin, elsewhere.fetch);
  await settled();
  assert.equal(moved.state.step, "ended");
  assert.deepEqual(elsewhere.paths, ["/api/v1/auth/status"]);

  const old = new Daemon([], { client: null });
  const outdated = SignIn.begin(origin, old.fetch);
  await settled();
  assert.equal(outdated.state.step, "ended");
  assert.deepEqual(old.paths, [
    "/api/v1/auth/status",
    "/api/v1/auth/device/start",
    "/api/v1/auth/device/cancel",
  ]);
});

void test("polls at the interval, slows down when told, and verifies the session", async () => {
  const daemon = new Daemon([
    pending,
    () => Response.json({ status: "slow_down" }),
    pending,
    complete,
  ]);
  const signIn = SignIn.begin(origin, daemon.fetch);
  await settled();
  assert.equal(step(signIn), "waiting");
  assert.equal(SignIn.current, signIn);
  signIn.wake();
  signIn.wake();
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
  assert.equal(state.profile.id, "piqueld.example.ts.net:8443");
  assert.equal(state.profile.session?.account.id, "user_1");
  const me = daemon.requests.find(({ path }) => path === "/api/v1/auth/me");
  assert.equal(me?.authorization, "Bearer secret");
  assert.equal(SignIn.current, undefined);
});

void test("a denial or an expiry ends the sign-in", async () => {
  const denied = SignIn.begin(
    origin,
    new Daemon([() => Response.json({ status: "denied" })]).fetch,
  );
  await settled();
  await elapse(5_000);
  assert.deepEqual(denied.state, { step: "ended", ended: { kind: "denied" } });

  const daemon = new Daemon(Array.from({ length: 120 }, () => pending));
  const expired = SignIn.begin(origin, daemon.fetch);
  await settled();
  for (let second = 0; second < 600; second += 5) await elapse(5_000);
  assert.deepEqual(expired.state, { step: "ended", ended: { kind: "expired" } });
});

void test("a session collected after cancelling is signed out", async () => {
  let answer: (response: Response) => void = () => undefined;
  const daemon = new Daemon([
    () =>
      new Promise((resolve) => {
        answer = resolve;
      }),
  ]);
  const signIn = SignIn.begin(origin, daemon.fetch);
  await settled();
  await elapse(5_000);
  await signIn.cancel();
  assert.deepEqual(signIn.state, { step: "ended", ended: { kind: "cancelled" } });
  answer(complete());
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

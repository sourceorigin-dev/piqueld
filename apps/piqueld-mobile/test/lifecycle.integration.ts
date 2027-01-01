import assert from "node:assert/strict";
import { test } from "node:test";

import { focusManager, QueryObserver } from "@tanstack/react-query";

import { dashboard, inspect } from "../src/deployments.ts";
import { LogHistory } from "../src/follow.ts";
import { Profiles, type Profile } from "../src/profiles.ts";
import {
  daemon,
  PermissionDenied,
  readAccount,
  SessionExpired,
  Unreachable,
} from "../src/session.ts";
import { Fixture, MemoryStorage } from "./fixture.ts";
import { runningService, until, withdraw } from "./lifecycle.ts";

await test("a switch cancels a real read and a live stream, and removing one login leaves the other intact", async (t) => {
  const alpha = await Fixture.start();
  t.after(() => alpha.close());
  const beta = await Fixture.start({ name: "beta" });
  t.after(() => beta.close());
  const { application, environment, deployment } = await runningService(alpha);
  const storage = new MemoryStorage();
  const started = Promise.withResolvers<AbortSignal>();
  const release = Promise.withResolvers<undefined>();
  const profiles = new Profiles(storage, async (request, init) => {
    const reply = await fetch(request, init);
    if (request.url === alpha.origin + "/api/v1/applications") {
      assert.ok(init.signal instanceof AbortSignal);
      started.resolve(init.signal);
      await release.promise;
    }
    return reply;
  });
  const ada = await alpha.signIn(profiles, "ada");
  const ben = await beta.signIn(profiles, "ben");
  profiles.select(ada);
  const late = assert.rejects(profiles.queries.query(profiles.query(ada)));
  const signal = await started.promise;
  assert.equal(signal.aborted, false);
  profiles.select(ben);
  release.resolve(undefined);
  await late;
  assert.equal(signal.aborted, true);
  assert.equal(profiles.queries.getQueryData(profiles.query(ada).queryKey), undefined);
  const limited = await profiles.queries.query(profiles.query(ben));
  assert.deepEqual(
    limited.applications.map(({ id, name }) => [id, name]),
    [[application.id, "beta-shared"]],
  );

  profiles.select(ada);
  const phone = new Profiles(storage);
  assert.deepEqual(phone.list(), [ada, ben]);
  const installation = await phone.queries.query(phone.query(ada));
  const shared = installation.applications.find((app) => app.id === application.id);
  const selected = shared?.environments.find((env) => env.id === environment.id);
  assert.ok(shared !== undefined && selected !== undefined);
  assert.equal(shared.name, "alpha-shared");
  const detail = await phone.queries.query(
    phone.read(ada, "deployment", (client, signal) =>
      inspect(client, signal, selected.id, deployment),
    ),
  );
  const url = dashboard(ada.origin, shared.id, selected, detail.operation.id);
  assert.equal(
    url,
    `${alpha.origin}/dashboard/applications/app-shared/environments/${environment.id}/deployments/${deployment}`,
  );

  const history = new LogHistory([]);
  const cancelled = assert.rejects(follow(phone, ada, history, environment.id));
  await until("Ada's output", () => history.lines.length > 0);
  phone.select(ben);
  await cancelled;
  await until("the previous stream to close", () => alpha.activeStreams === 0);
  assert.equal(phone.queries.getQueryCache().getAll().length, 0);
  assert.deepEqual(await phone.queries.query(phone.query(ben)), limited);

  const token = storage.get(ada.id);
  assert.ok(token !== undefined && token !== "");
  const previous = daemon(ada.origin, fetch, token);
  phone.end(ada, true);
  assert.equal(storage.getItem(ada.id), "");
  await until("server logout", async () => {
    try {
      await readAccount(previous, ada.account.id, t.signal);
      return false;
    } catch (error) {
      if (error instanceof SessionExpired) return true;
      throw error;
    }
  });
  const restored = new Profiles(storage);
  assert.deepEqual(restored.list(), [ben]);
  assert.deepEqual(await restored.queries.query(restored.query(ben)), limited);
});

await test("stale data survives a broken path and refreshes on focus even when the daemon isn't ready", async (t) => {
  const fixture = await Fixture.start({ backend: "stub" });
  t.after(() => fixture.close());
  const profiles = new Profiles(new MemoryStorage());
  const ada = await fixture.signIn(profiles, "ada");
  const { queries } = profiles;
  const observer = new QueryObserver(queries, { ...profiles.query(ada), staleTime: 0 });
  queries.mount();
  const stop = observer.subscribe(() => undefined);
  t.after(() => {
    stop();
    queries.unmount();
    focusManager.setFocused(undefined);
  });
  const before = await observer.refetch();
  assert.equal(before.data?.applications.length, 2);
  fixture.disconnect();
  const stale = await observer.refetch();
  assert.ok(stale.error instanceof Unreachable);
  assert.equal(stale.data, before.data);
  assert.equal(stale.dataUpdatedAt, before.dataUpdatedAt);
  focusManager.setFocused(false);
  fixture.connect();
  focusManager.setFocused(true);
  await until("automatic refresh", () => observer.getCurrentResult().isSuccess);
  assert.ok(observer.getCurrentResult().dataUpdatedAt > before.dataUpdatedAt);
  assert.equal(await queries.query(profiles.liveness(ada)), true);
  const health = await queries.query(profiles.health(ada));
  assert.equal(health.dependencies.data?.ready, false);
  assert.equal(health.dependencies.data.docker.status, "failed");
});

function follow(profiles: Profiles, profile: Profile, history: LogHistory, id: string) {
  return profiles.queries.query(
    profiles.read(profile, `follow/${id}`, (client, signal) =>
      history.follow(client, signal, id, { service: "web" }, () => undefined),
    ),
  );
}

await test("live logs resume from the newest task, rotate the buffer and erase revoked output", async (t) => {
  const fixture = await Fixture.start();
  t.after(() => fixture.close());
  const { environment } = await runningService(fixture);
  const cursors: (string | null)[] = [];
  const profiles = new Profiles(new MemoryStorage(), (request, init) => {
    const url = new URL(request.url);
    if (url.pathname.endsWith("/logs/stream")) cursors.push(url.searchParams.get("after"));
    return fetch(request, init);
  });
  const ben = await fixture.signIn(profiles, "ben");
  const history = new LogHistory([]);
  const interrupted = assert.rejects(follow(profiles, ben, history, environment.id));
  await until("the first record", () => history.lines.length > 0);
  fixture.disconnect();
  await interrupted;
  const newest = history.after;
  const first = history.lines.at(-1);
  assert.ok(newest !== undefined && first !== undefined);
  const count = first.order + 1;
  history.append(
    Array.from({ length: 3001 }, (_, i) => ({
      ...first,
      task_id: "previous",
      timestamp: "2000-01-01T00:00:00.000000000Z",
      message: String(i),
    })),
  );
  assert.equal(history.lines.length, 3000);
  assert.equal(history.lines[0]?.message, "1");
  assert.equal(history.lines[0].order, count + 1);
  fixture.connect();
  const denied = assert.rejects(follow(profiles, ben, history, environment.id), PermissionDenied);
  await until("new output after reconnect", () => history.after !== newest);
  assert.deepEqual(cursors, [null, newest]);
  assert.equal(history.lines.length, 3000);
  assert.equal(history.lines.at(-1)?.task_id, first.task_id);
  await withdraw(fixture);
  await denied;
  assert.deepEqual(history.lines, []);
  assert.equal(history.after, undefined);
  await until("the refused stream to close", () => fixture.activeStreams === 0);
  assert.deepEqual((await profiles.queries.query(profiles.query(ben))).applications, []);
});

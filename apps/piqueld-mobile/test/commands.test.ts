import assert from "node:assert/strict";
import { test } from "node:test";

import { modify } from "../src/lifecycle.ts";
import { changeSecret } from "../src/secrets.ts";
import { perform } from "../src/maintenance.ts";
import { manifest } from "../src/document.ts";
import { submit, saveService } from "../src/commands.ts";
import { Profiles } from "../src/profiles.ts";
import { daemon } from "../src/session.ts";
import { sample, sampleDeployments } from "../src/sample.ts";

void test("a confirmed change rechecks the target and never retries a dropped reply", async () => {
  const [application] = sample.applications;
  assert.ok(application !== undefined);
  const [environment] = application.environments;
  assert.ok(environment !== undefined);
  const [latest] = sampleDeployments(environment);
  assert.ok(latest !== undefined);
  const target = {
    application,
    environment: { ...environment, latest_operation: latest.operation },
  };
  const account = { id: "1", username: "ada" };
  const items = new Map<string, string>();
  const writes: Request[] = [];
  let generation = application.generation;
  let scope = application.id;
  const profiles = new Profiles(
    {
      getItem: (key) => items.get(key) ?? null,
      setItem: (key, value) => {
        items.set(key, value);
      },
    },
    (request) => {
      if (request.method === "POST") {
        writes.push(request);
        return Promise.reject(new TypeError("disconnected"));
      }
      return Promise.resolve(
        Response.json(
          request.url.endsWith("/me")
            ? { user: account, grants: [{ permission: "apps:deploy", applications: [scope] }] }
            : {
                data: {
                  items: [{ ...application, generation, environments: [target.environment] }],
                },
              },
        ),
      );
    },
  );
  const profile = profiles.add({ origin: "https://one.example", token: "sample", account });
  const signal = new AbortController().signal;
  const stop = () =>
    profiles.change(profile, signal, (client, current) =>
      submit(client, current, target, "Stop", "request-1", signal),
    );
  generation++;
  await assert.rejects(stop(), /changed/);
  generation--;
  scope = "another-app";
  await assert.rejects(stop(), /apps:deploy/);
  scope = application.id;
  await assert.rejects(stop(), /may have started/);
  profiles.add({ origin: "https://two.example", token: "second", account });
  await assert.rejects(stop(), /Select this profile/);
  assert.equal(writes.length, 1);
  assert.equal(
    writes[0]?.url,
    `https://one.example/api/v1/environments/${environment.id}/stop?expected_generation=${String(generation)}`,
  );
  assert.equal(writes[0].headers.get("Idempotency-Key"), "request-1");
});

void test("restore sends the captured deployment ID and follows the new operation", async () => {
  const [application] = sample.applications;
  assert.ok(application !== undefined);
  const [environment] = application.environments;
  assert.ok(environment !== undefined);
  const accepted = { operation_id: "op-new", environment_id: environment.id, generation: 6 };
  let body: unknown;
  const client = daemon("https://one.example", async (request) => {
    assert.equal(new URL(request.url).pathname, `/api/v1/environments/${environment.id}/restore`);
    body = await request.json();
    return Response.json({ data: accepted }, { status: 202 });
  });
  const result = await submit(
    client,
    { applications: [application], grants: [{ permission: "apps:deploy" }] },
    { application, environment },
    { restore: "op-old" },
    "request-2",
    new AbortController().signal,
  );
  assert.deepEqual(body, { deployment: "op-old" });
  assert.deepEqual(result, accepted);
});

void test("promotion pins the reviewed deployment or release and the destination generation", async () => {
  const [application] = sample.applications;
  const environment = application?.environments[0];
  assert.ok(application !== undefined && environment?.source.type === "promoted");
  const source = environment.source.environment;
  const requests: Request[] = [];
  const client = daemon("https://one.example", (request) => {
    requests.push(request);
    return Promise.resolve(
      Response.json({
        data: { environment_id: environment.id, operation_id: "op-new", release_id: "rel-tested" },
      }),
    );
  });
  const promote = (id: string, byRelease = false, release = "rel-tested") =>
    submit(
      client,
      { applications: [application], grants: [{ permission: "apps:deploy" }] },
      { application, environment },
      {
        promote: byRelease ? "release" : { deployment: "op-reviewed" },
        release,
        source: id,
      },
      "request-3",
      new AbortController().signal,
    );
  await assert.rejects(promote("other"), /source changed/);
  await promote(source);
  assert.equal(requests.length, 1);
  assert.equal(
    requests[0]?.url,
    `https://one.example/api/v1/environments/${environment.id}/promote`,
  );
  assert.deepEqual(await requests[0].json(), {
    deployment: "op-reviewed",
    expected_generation: application.generation,
  });
  await assert.rejects(promote(source, true, "rel-other"), /No confirmation/);
  await promote(source, true);
  assert.deepEqual(await requests[2]?.json(), {
    release: "rel-tested",
    expected_generation: application.generation,
  });
});

void test("service edits require write access and save the reviewed revision without deploying", async () => {
  const [application] = sample.applications;
  assert.ok(application !== undefined);
  const writes: Request[] = [];
  const client = daemon("https://one.example", (request) => {
    writes.push(request);
    return Promise.resolve(
      Response.json({ data: { application_id: application.id, generation: 6 } }),
    );
  });
  const save = (
    value: number | string,
    permission: "apps:write" | "apps:deploy",
    generation = application.generation,
  ) =>
    saveService(
      client,
      { applications: [{ ...application, generation }], grants: [{ permission }] },
      application,
      "api",
      value,
      String(value),
      new AbortController().signal,
    );
  await assert.rejects(save(2, "apps:deploy"), /apps:write/);
  await assert.rejects(save(2, "apps:write", 6), /changed/);
  await save(2, "apps:write");
  await save("api:v6", "apps:write");
  assert.equal(writes.length, 2);
  for (const request of writes) {
    const url = new URL(request.url);
    assert.equal(request.method, "PUT");
    assert.equal(url.searchParams.get("deploy"), "false");
    assert.equal(url.searchParams.get("expected_generation"), "5");
    assert.deepEqual(await request.json(), {
      value: url.pathname.endsWith("/replicas") ? 2 : "api:v6",
    });
  }
});

void test("manifest review and save send the same TOML and pin both identity and revision", async () => {
  const [base] = sample.applications;
  assert.ok(base !== undefined);
  const requests: Request[] = [];
  const client = daemon("https://one.example", (request) => {
    requests.push(request);
    return Promise.resolve(
      Response.json({
        data: {
          application_id: base.id,
          generation: base.generation,
          changes: [],
          rollouts: [],
          plan: { diagnostics: [] },
        },
      }),
    );
  });
  const draft = { base, text: 'name = "hello"\n' };
  const signal = new AbortController().signal;
  const current = { applications: [base], grants: [{ permission: "apps:write" as const }] };
  await manifest(client, current, draft, signal, { environment: "staging-id" });
  await assert.rejects(
    manifest(client, current, draft, signal, { key: "key", remove: ["staging"] }),
    /apps:delete/,
  );
  await manifest(client, current, draft, signal, { key: "key" });
  await assert.rejects(
    manifest(
      client,
      { ...current, applications: [{ ...base, generation: base.generation + 1 }] },
      draft,
      signal,
      { key: "key" },
    ),
    /changed/,
  );
  await assert.rejects(
    manifest(
      client,
      { ...current, grants: [{ permission: "admin", applications: ["another"] }] },
      draft,
      signal,
      { key: "key" },
    ),
    /permission/,
  );
  assert.equal(requests.length, 2);
  for (const request of requests) {
    assert.equal(request.headers.get("Content-Type"), "application/toml");
    assert.equal(request.headers.get("X-Expected-Generation"), String(base.generation));
    assert.equal(request.headers.get("X-Expected-Application-Id"), base.id);
    assert.equal(await request.text(), draft.text);
  }
  assert.equal(new URL(requests[0]?.url ?? "").searchParams.get("environment"), "staging-id");
  assert.equal(requests[1]?.url, "https://one.example/api/v1/applications/apply?deploy=false");
});

void test("rollback cannot silently become a database restore after review", async () => {
  const backup = { name: "pre-41", schema_version: 41, taken_by: "0.1.0", created_at_ms: 125 };
  const reviewed = {
    current: { number: "0.2.0" },
    channel: "stable",
    checks: true,
    install: "script",
    available: false,
    previous: "0.1.0",
    backups: [backup],
  };
  const next = { ...reviewed, rollback_restores: backup.name };
  const writes: Request[] = [];
  const client = daemon("https://one.example", (request) => {
    if (request.method === "POST") writes.push(request);
    return Promise.resolve(Response.json({ data: next }));
  });
  const signal = new AbortController().signal;
  await assert.rejects(perform(client, signal, reviewed, "Roll back"), /changed/);
  await assert.rejects(perform(client, signal, next, { ...backup, created_at_ms: 126 }), /changed/);
  assert.equal(writes.length, 0);
  await perform(client, signal, next, backup);
  assert.equal(writes[0]?.url, "https://one.example/api/v1/system/updates/restore");
  assert.deepEqual(await writes[0].json(), { backup: backup.name });
});

void test("renaming recreates an environment and requires both permissions", async () => {
  const [app] = sample.applications;
  assert.ok(app !== undefined);
  const [env] = app.environments;
  assert.ok(env !== undefined);
  const requests: Request[] = [];
  const client = daemon("https://one.example", (request) => {
    requests.push(request);
    return Promise.resolve(Response.json({ data: { ...env, name: "qa", id: "replacement" } }));
  });
  const rename = (remove: boolean) =>
    modify(
      client,
      {
        applications: [app],
        grants: remove
          ? [{ permission: "apps:write" }, { permission: "apps:delete" }]
          : [{ permission: "apps:write" }],
      },
      app,
      { kind: "rename", env, name: "qa" },
      "rename-key",
      new AbortController().signal,
    );
  await assert.rejects(rename(false), /apps:delete/);
  await rename(true);
  assert.equal(requests.length, 1);
  assert.deepEqual(await requests[0]?.json(), { name: "qa", expected_generation: app.generation });
});

void test("stored secrets start closed and replacement pins access without exposing the value in the URL", async () => {
  const [app] = sample.applications;
  assert.ok(app !== undefined);
  const requests: Request[] = [];
  const secret = {
    name: "example",
    generation: 5,
    updated_at_ms: 30,
    access: { environments: { only: ["qa"] }, previews: false },
  };
  const client = daemon("https://one.example", (request) => {
    requests.push(request);
    return Promise.resolve(Response.json({ data: secret }));
  });
  const current = { applications: [app], grants: [{ permission: "secrets:write" as const }] };
  const value = "  just à fixture  ";
  const edit = { kind: "value" as const, name: secret.name, value };
  const signal = new AbortController().signal;
  await changeSecret(client, current, app, edit, signal);
  await changeSecret(client, current, app, { ...edit, existing: secret }, signal);
  const [create, replace] = requests;
  assert.ok(create !== undefined && replace !== undefined);
  assert.equal(create.headers.get("X-Expected-Generation"), "0");
  assert.deepEqual(Object.fromEntries(new URL(create.url).searchParams), {
    environments: "",
    previews: "false",
  });
  assert.equal(replace.headers.get("X-Expected-Generation"), "5");
  assert.deepEqual(Object.fromEntries(new URL(replace.url).searchParams), {
    expected_environments: "qa",
    expected_previews: "false",
  });
  assert.equal(replace.headers.get("Content-Type"), "application/octet-stream");
  assert.equal(await replace.text(), value);
});

void test("environment policy edits use the name within the application and never deploy", async () => {
  const [app] = sample.applications;
  assert.ok(app !== undefined);
  const [env] = app.environments;
  assert.ok(env !== undefined);
  const writes: Request[] = [];
  const client = daemon("https://one.example", (request) => {
    writes.push(request);
    return Promise.resolve(
      Response.json({ data: { application_id: app.id, generation: app.generation + 1 } }),
    );
  });
  const current = { applications: [app], grants: [{ permission: "apps:write" as const }] };
  await modify(
    client,
    current,
    app,
    { kind: "rollback", env, value: null },
    "policy-key",
    new AbortController().signal,
  );
  const [write] = writes;
  assert.ok(write !== undefined);
  const url = new URL(write.url);
  assert.equal(
    url.pathname,
    ["", "api", "v1", "applications", app.id, "environments", env.name, "rollback"].join("/"),
  );
  assert.equal(url.searchParams.get("deploy"), "false");
  assert.equal(url.searchParams.get("expected_generation"), String(app.generation));
  assert.deepEqual(await write.json(), { value: null });
});

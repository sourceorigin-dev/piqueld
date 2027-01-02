import assert from "node:assert/strict";
import { execFileSync } from "node:child_process";
import { mkdtemp, writeFile } from "node:fs/promises";
import { join } from "node:path";
import { env } from "node:process";
import { randomUUID } from "node:crypto";
import { test, type TestContext } from "node:test";
import { setTimeout as delay } from "node:timers/promises";
import type { Client, Schemas } from "@piqueld/client";

import {
  configure,
  createApplication,
  submit,
  type Action,
  type Configuration,
  type Target,
} from "../src/commands.ts";
import { attempts, history, inspect, snapshot } from "../src/deployments.ts";
import { modify, type Edit } from "../src/lifecycle.ts";
import { changePreview } from "../src/preview.ts";
import { plan } from "../src/promotion.ts";
import { changeSecret } from "../src/secrets.ts";
import type { Installation } from "../src/session.ts";
import { writer } from "./writer.ts";

const web: Schemas["Service"] = {
  name: "web",
  replicas: 1,
  receives_telemetry: false,
  source: { type: "image", image: "nginx:stable" },
};
const job: Schemas["Job"] = {
  name: "migrate",
  service: "web",
  command: ["migrate"],
  run: "before-rollout",
  timeout_seconds: 30,
  volume_access: "read-only",
  stop_service: false,
};

async function application(t: TestContext) {
  const { fixture, profiles, profile, writes } = await writer(t);
  const { signal } = t;
  const change = <T>(send: (client: Client, current: Installation) => Promise<T>) =>
    profiles.change(profile, signal, send);
  const id = await change((client, current) =>
    createApplication(client, current, "store", randomUUID(), signal),
  );
  const { admin } = fixture;
  const saved = async () => {
    const { data, error } = await admin.GET("/api/v1/applications/{id}", {
      params: { path: { id } },
    });
    assert.ok(data !== undefined, JSON.stringify(error));
    return data.data;
  };
  const read = async () => {
    const { data, error } = await admin.GET("/api/v1/applications");
    assert.ok(data !== undefined, JSON.stringify(error));
    const app = data.data.items.find((row) => row.id === id);
    assert.ok(app !== undefined);
    return app;
  };
  const target = async (name: string) => {
    const application = await read();
    const environment = application.environments.find((row) => row.name === name);
    assert.ok(environment !== undefined, name);
    return { application, environment };
  };
  const edit = async (action: Edit) => {
    const app = await read();
    await change((client, current) => modify(client, current, app, action, randomUUID(), signal));
  };
  const save = async (action: Configuration) => {
    const app = await read();
    const revision = await change((client, current) =>
      configure(client, current, app, action, randomUUID(), signal),
    );
    const result = await saved();
    assert.equal(result.generation, revision);
    assert.equal(revision, app.generation + 1);
    return result.application.spec;
  };
  assert.equal((await saved()).application.metadata.name, "store");
  await edit({ kind: "create", input: { name: "staging" } });
  const staging = (await target("staging")).environment.id;
  const spec = await save({ add: web });
  assert.partialDeepStrictEqual(spec.services, [
    { name: web.name, source: web.source, replicas: 1 },
  ]);
  return { fixture, writes, change, id, staging, target, saved, edit, save, admin };
}

await test("each mobile editor changes the saved manifest without starting a deployment", async (t) => {
  const { admin, save, edit, target, saved, change, id, writes } = await application(t);
  const { signal } = t;
  const initial = await target("staging");
  const draft = { service: "web", part: "replicas", body: { value: 2 } } as const;
  const concurrent = await change(async (client, reviewed) => {
    const source = { type: "image", image: "nginx:alpine" } as const;
    const updated = await save({ service: "web", part: "source", body: { value: source } });
    assert.deepEqual(updated.services[0]?.source, source);
    await assert.rejects(
      configure(client, reviewed, initial.application, draft, randomUUID(), signal),
      /changed since inspection/i,
    );
    return updated;
  });
  const before = writes.length;
  await assert.rejects(
    change((client, current) =>
      configure(client, current, initial.application, draft, randomUUID(), signal),
    ),
    /application changed/i,
  );
  assert.equal(writes.length, before);
  assert.deepEqual((await saved()).application.spec, concurrent);
  const edits: Configuration[] = [
    draft,
    {
      service: "web",
      part: "resources",
      body: { value: { cpu_millis: 500, memory_bytes: 67108864 } },
    },
    {
      service: "web",
      part: "rollout",
      body: { value: { order: "stop-first", monitor_seconds: 15 } },
    },
    { service: "web", part: "process", body: { command: ["server"], arguments: ["--verbose"] } },
    { service: "web", part: "environment", body: { value: { PORT: "8080" } } },
    {
      service: "web",
      part: "files",
      body: { value: [{ target: "/etc/site", mode: "0444", content: "ready" }] },
    },
    {
      service: "web",
      part: "healthcheck",
      body: {
        value: {
          type: "http",
          port: 8080,
          path: "/health",
          interval_seconds: 10,
          timeout_seconds: 3,
          retries: 3,
          start_period_seconds: 5,
        },
      },
    },
    {
      service: "web",
      part: "security",
      body: {
        value: {
          user: "1000",
          read_only_root: false,
          drop_capabilities: true,
          no_new_privileges: true,
        },
      },
    },
    {
      part: "variables",
      body: {
        value: {
          defaults: { region: "east", domain: "store.example.com" },
          environments: { staging: { region: "west", domain: "staging.example.com" } },
          previews: { region: "north" },
        },
      },
    },
    {
      part: "generated-secrets",
      body: {
        value: [{ name: "session", generate: { type: "random", bytes: 32, encoding: "hex" } }],
      },
    },
    {
      service: "web",
      part: "secrets",
      body: { value: [{ name: "session", target: "/run/secrets/session" }] },
    },
    { part: "volumes", body: { value: [{ name: "data" }] } },
    {
      service: "web",
      part: "mounts",
      body: { value: [{ volume: "data", target: "/data", read_only: true }] },
    },
    {
      part: "routes",
      body: {
        value: [
          { hostname: "${{ vars.domain }}", service: "web", port: 8080, visibility: "private" },
        ],
      },
    },
    { part: "jobs", body: { value: [job] } },
    {
      part: "exports",
      body: { value: [{ service: "web", applications: ["reader"], previews: false }] },
    },
    { part: "imports", body: { value: [{ application: "db", service: "postgres" }] } },
    { add: { ...web, name: "worker" } },
    { service: "worker", part: "name", body: { value: "collector" } },
    { service: "collector", part: "receives-telemetry", body: { value: true } },
    { service: "web", part: "depends-on", body: { value: ["collector"] } },
  ];
  for (const action of edits) await save(action);
  await edit({ kind: "visibility", env: initial.environment, value: "private" });
  await edit({ kind: "rollback", env: initial.environment, value: "automatic" });
  const {
    application: { spec },
  } = await saved();
  assert.partialDeepStrictEqual(spec, {
    environments: {
      staging: { visibility: "private", rollback: "automatic", variables: { region: "west" } },
    },
    variables: { region: "east" },
    previews: { variables: { region: "north" } },
    secrets: [{ name: "session", generate: { bytes: 32 } }],
    volumes: [{ name: "data" }],
    routes: [{ hostname: "${{ vars.domain }}", service: "web", port: 8080 }],
    jobs: [{ name: job.name, service: job.service, command: job.command, run: job.run }],
    exports: [{ service: "web", applications: ["reader"] }],
    imports: [{ application: "db", service: "postgres" }],
    services: [
      { name: "collector", receives_telemetry: true },
      {
        name: "web",
        replicas: 2,
        resources: { cpu_millis: 500, memory_bytes: 67108864 },
        rollout: { order: "stop-first", monitor_seconds: 15 },
        command: ["server"],
        arguments: ["--verbose"],
        environment: { PORT: "8080" },
        files: [{ target: "/etc/site", content: "ready" }],
        healthcheck: { port: 8080, path: "/health" },
        security: { user: "1000", no_new_privileges: true },
        secrets: [{ name: "session", target: "/run/secrets/session" }],
        mounts: [{ volume: "data", target: "/data" }],
        depends_on: ["collector"],
      },
    ],
  });
  const secrets = async () => {
    const { data, error } = await admin.GET("/api/v1/applications/{id}/secrets", {
      params: { path: { id } },
    });
    assert.ok(data !== undefined, JSON.stringify(error));
    return data.data;
  };
  const { application: app, environment } = await target("staging");
  const secret = (edit: Parameters<typeof changeSecret>[3]) =>
    change((client, current) => changeSecret(client, current, app, edit, signal));
  await secret({ kind: "value", name: "token", value: "test-only" });
  const [stored] = await secrets();
  assert.ok(stored !== undefined);
  assert.deepEqual(stored.access.environments, { only: [] });
  await secret({
    kind: "access",
    secret: stored,
    access: { environments: { only: [environment.id] }, previews: false },
  });
  const [scoped] = await secrets();
  assert.ok(scoped !== undefined);
  assert.deepEqual(scoped.access.environments, { only: [environment.id] });
  await secret({ kind: "delete", secret: scoped });
  assert.deepEqual(await secrets(), []);
  for (const env of app.environments) {
    assert.equal(env.latest_operation ?? null, null);
    assert.deepEqual((await history(admin, signal, env.id)).items, []);
  }
});

async function finished(client: Client, signal: AbortSignal, id: string, operation: string) {
  const until = Date.now() + 30000;
  for (;;) {
    const detail = await inspect(client, signal, id, operation);
    if (!["requested", "running"].includes(detail.operation.state)) return detail;
    assert.ok(Date.now() < until, JSON.stringify(detail.operation));
    await delay(100, undefined, { signal });
  }
}

await test("lost deploy response, failed retry, promotion and restore preserve one history", async (t) => {
  const { fixture, admin, staging, save, target, edit, writes, change } = await application(t);
  const { signal } = t;
  const send = (to: Target, action: Action) =>
    change((client, current) => submit(client, current, to, action, randomUUID(), signal));
  const follow = async (to: Target, action: Action) => {
    const accepted = await send(to, action);
    return finished(admin, signal, to.environment.id, accepted.operation_id);
  };
  await save({ part: "volumes", body: { value: [{ name: "data" }] } });
  await save({
    service: "web",
    part: "mounts",
    body: { value: [{ volume: "data", target: "/data", read_only: false }] },
  });
  await save({ part: "jobs", body: { value: [job] } });
  await edit({ kind: "create", input: { name: "live", promote_from: staging } });
  const route = `/api/v1/environments/${staging}/deploy`;
  fixture.dropResponse("POST", route);
  const reviewed = await target("staging");
  await assert.rejects(send(reviewed, "Deploy"), /may have started/);
  const [first] = (await history(admin, signal, staging)).items;
  assert.ok(first !== undefined);
  const deployed = await finished(admin, signal, staging, first.operation.id);
  assert.equal(deployed.operation.state, "succeeded", JSON.stringify(deployed.operation));
  assert.equal(
    deployed.steps?.some((step) => step.phase === "run_job" && step.state === "succeeded"),
    true,
  );
  await assert.rejects(send(reviewed, "Deploy"), /environment changed/i);
  assert.equal(writes.filter((path) => path === route).length, 1);
  assert.equal((await history(admin, signal, staging)).items.length, 1);
  const destination = await target("live");
  const review = await change((client) => plan(client, signal, destination, undefined));
  assert.equal(review.deployment, first.operation.id);
  assert.equal(review.release, deployed.release);
  assert.deepEqual(review.volumes, ["data"]);
  assert.equal(review.blocked, false, review.warnings.join(", "));
  const promoted = await follow(destination, {
    source: staging,
    release: review.release,
    promote: { deployment: first.operation.id },
  });
  assert.equal(promoted.operation.state, "succeeded", JSON.stringify(promoted.operation));
  assert.equal(promoted.release, deployed.release);
  assert.equal(
    promoted.steps?.some((step) => step.phase === "run_job"),
    true,
  );
  const edited = await save({
    service: "web",
    part: "source",
    body: { value: { type: "image", image: "nginx:missing" } },
  });
  const failed = await follow(await target("staging"), "Deploy");
  assert.equal(failed.operation.state, "failed");
  assert.ok(typeof failed.operation.error_message === "string");
  const again = await follow(await target("staging"), "Retry");
  assert.equal(again.operation.id, failed.operation.id);
  assert.equal(again.operation.attempt, failed.operation.attempt + 1);
  assert.equal(again.operation.state, "failed");
  assert.equal((await attempts(admin, signal, again.operation))[0]?.state, "failed");
  const restored = await follow(await target("staging"), { restore: first.operation.id });
  assert.equal(restored.operation.state, "succeeded", JSON.stringify(restored.operation));
  assert.equal(restored.origin?.type, "restore");
  assert.equal(
    restored.steps?.some((step) => step.phase === "run_job"),
    false,
  );
  const captured = await snapshot(admin, signal, staging, restored.operation.id);
  assert.deepEqual(captured.template.spec.services[0]?.source, web.source);
  assert.notDeepEqual(captured.template.spec.services[0].source, edited.services[0]?.source);
});

await test("deleting a branch preview removes only its environment", async (t) => {
  const { fixture, admin, id, staging, edit, change, saved } = await application(t);
  const { signal } = t;
  const repo = await mkdtemp(join(fixture.directory, "repo-"));
  const environment: Record<string, string | undefined> = env;
  const git = (...args: string[]) =>
    execFileSync("git", args, {
      cwd: repo,
      env: { NODE_ENV: "test", PATH: environment.PATH, HOME: repo, GIT_CONFIG_NOSYSTEM: "1" },
      stdio: "pipe",
    });
  git("init", "--initial-branch=main");
  await writeFile(
    join(repo, "app.toml"),
    `api_version = "piqueld.dev/v1alpha1"
kind = "Application"
[metadata]
name = "store"
[[spec.services]]
name = "web"
[spec.services.source]
type = "image"
image = "nginx:stable"
`,
  );
  git("add", "app.toml");
  git("-c", "user.name=Ada", "-c", "user.email=ada@example.com", "commit", "-m", "Preview");
  git("branch", "topic");
  const repository = {
    path: "app.toml",
    repository: { url: repo, branch: "main" },
    sync: { mode: "off" as const },
  };
  await edit({ kind: "repository", value: repository, wasSyncing: false });
  assert.partialDeepStrictEqual((await saved()).application.spec.manifest, {
    path: repository.path,
    repository: repository.repository,
  });
  assert.deepEqual((await history(admin, signal, staging)).items, []);
  const preview = await change((client, current) =>
    changePreview(client, current, id, { branch: "topic" }, randomUUID(), signal),
  );
  assert.ok(preview.id !== undefined);
  const previewId = preview.id;
  const [first] = (await history(admin, signal, previewId)).items;
  assert.ok(first !== undefined);
  const result = await finished(admin, signal, previewId, first.operation.id);
  assert.equal(result.operation.state, "succeeded", JSON.stringify(result.operation));
  const list = async () => {
    const { data, error } = await admin.GET("/api/v1/applications/{id}/previews", {
      params: { path: { id } },
    });
    assert.ok(data !== undefined, JSON.stringify(error));
    return data.data;
  };
  assert.equal((await list())[0]?.preview.id, previewId);
  await change((client, current) =>
    changePreview(client, current, id, { id: previewId, action: "Delete" }, randomUUID(), signal),
  );
  const until = Date.now() + 15000;
  while ((await list()).length > 0) {
    assert.ok(Date.now() < until, "preview was not removed");
    await delay(100, undefined, { signal });
  }
  assert.deepEqual((await history(admin, signal, staging)).items, []);
});

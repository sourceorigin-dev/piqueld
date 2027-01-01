import assert from "node:assert/strict";
import { test } from "node:test";

import type { Schemas } from "@piqueld/client";

import { liveness, readHealth } from "../src/health.ts";
import { checks, summary } from "../src/healthStatus.ts";
import { sample } from "../src/sample.ts";
import { daemon, PermissionDenied, SessionExpired, type Transport } from "../src/session.ts";

const origin = "https://example.ts.net";
const ready = { status: "ready" };
const check = { ready: true, database: ready, docker: ready, swarm: ready };
const gateway = { enabled: true, healthy: true, message: "", routes: [] };
const pending = { value: "Pending", tone: "pending" };

function read(readiness: Response, overview: Response) {
  const session = daemon(
    origin,
    (request) => {
      switch (new URL(request.url).pathname) {
        case "/api/v1/system/readiness":
          return Promise.resolve(readiness);
        case "/api/v1/overview":
          return Promise.resolve(overview);
        default:
          throw new Error("Unexpected request");
      }
    },
    "mobile",
  );
  return readHealth(session, new AbortController().signal);
}

await test("a live listener can report a failed Swarm and still return scoped findings", async () => {
  const probe: Transport = (request, init) => {
    assert.equal(request.url, `${origin}/health`);
    assert.equal(request.headers.has("Authorization"), false);
    assert.equal(init.credentials, "omit");
    assert.equal(init.redirect, "error");
    return Promise.resolve(Response.json({ status: "ok" }));
  };
  assert.ok(await liveness(origin, probe, new AbortController().signal));
  const failed = {
    ...check,
    ready: false,
    swarm: { status: "failed", message: "No manager" },
    ingress: { ...gateway, readiness: "pending" },
  };
  const result = await read(
    Response.json({ data: failed }, { status: 503 }),
    Response.json({ data: sample.overview }),
  );
  assert.deepEqual(result.dependencies.data, failed);
  assert.deepEqual(result.applications.data?.problems, sample.overview.problems);
  assert.deepEqual(summary(checks({ data: result, error: null })), {
    home: { value: "Needs attention", tone: "warn" },
    server: { value: "Swarm", tone: "bad" },
    details: [
      { title: "Swarm", value: "Failed", tone: "bad", detail: "No manager" },
      { title: "HTTPS ingress", ...pending },
    ],
  });
});

await test("ingress failure, denied reads and a revoked session remain separate", async () => {
  const denied = () =>
    Response.json(
      { code: "permission_denied", message: "Missing permission", request_id: "1" },
      { status: 403 },
    );
  const ingress = { enabled: true, healthy: false, message: "Tunnel disconnected", routes: [] };
  const result = await read(Response.json({ data: { ...check, ingress } }), denied());
  assert.equal(result.dependencies.data?.ready, true);
  assert.deepEqual(result.dependencies.data.ingress, ingress);
  assert.deepEqual(result.applications, { data: undefined });
  const limited = await read(denied(), Response.json({ data: sample.overview }));
  assert.ok(limited.dependencies.error instanceof PermissionDenied);
  assert.equal(limited.applications.data?.applications, sample.overview.applications);
  const revoked = Response.json(
    { code: "authentication_required", message: "Expired", request_id: "1" },
    { status: 401 },
  );
  await assert.rejects(read(revoked, denied()), SessionExpired);
});

async function ingressChecks(ingress: Schemas["IngressStatus"]) {
  const data = await read(
    Response.json({ data: { ...check, ingress } }),
    Response.json({ data: sample.overview }),
  );
  return checks({ data, error: null });
}

await test("starting and applying a tunnel change both keep Home and Server pending", async () => {
  for (const [healthy, message] of [
    [false, "Starting the gateway"],
    [true, "Applying the tunnel change"],
  ] as const) {
    const rows = await ingressChecks({ ...gateway, healthy, message, readiness: "pending" });
    assert.deepEqual(summary(rows), {
      home: pending,
      server: pending,
      details: [{ title: "HTTPS ingress", ...pending, detail: message }],
    });
  }
});

await test("a private node waiting for approval stays visible alongside a degraded gateway", async () => {
  const node: Schemas["PrivateIngressStatus"] = {
    enabled: true,
    healthy: false,
    readiness: "pending",
    state: "NeedsMachineAuth",
    addresses: [],
    message: "Approve the node",
  };
  const waiting = { title: "Private traffic", ...pending, detail: node.message };
  const rows = await ingressChecks({ ...gateway, readiness: "ready", private: node });
  assert.deepEqual(rows.at(-2), { title: "HTTPS ingress", value: "Ready", tone: "ok" });
  assert.deepEqual(summary(rows), { home: pending, server: pending, details: [waiting] });
  const degraded = await ingressChecks({
    ...gateway,
    healthy: false,
    readiness: "degraded",
    message: "Tunnel disconnected",
    private: node,
  });
  assert.deepEqual(summary(degraded), {
    home: { value: "Needs attention", tone: "warn" },
    server: { value: "HTTPS ingress", tone: "warn" },
    details: [
      { title: "HTTPS ingress", value: "Degraded", tone: "warn", detail: "Tunnel disconnected" },
      waiting,
    ],
  });
});

await test("older daemons still report ingress health without readiness", async () => {
  const rows = await ingressChecks(gateway);
  assert.deepEqual(rows.at(-1), { title: "HTTPS ingress", value: "Healthy", tone: "ok" });
  assert.deepEqual(summary(rows), {
    home: { value: "Ready to deploy", tone: "ok" },
    server: { value: "Ready", tone: "ok" },
    details: [],
  });
  const failed = await ingressChecks({ ...gateway, healthy: false });
  assert.deepEqual(failed.at(-1), { title: "HTTPS ingress", value: "Unhealthy", tone: "warn" });
});

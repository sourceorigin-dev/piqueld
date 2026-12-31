import assert from "node:assert/strict";
import { test } from "node:test";

import { liveness, readHealth } from "../src/health.ts";
import { sample } from "../src/sample.ts";
import { daemon, PermissionDenied, SessionExpired, type Transport } from "../src/session.ts";

const origin = "https://example.ts.net";
const user = { id: "1", username: "ada" };
const ready = { status: "ready" };
const check = { ready: true, database: ready, docker: ready, swarm: ready };

function read(readiness: Response, overview: Response) {
  const session = daemon(
    origin,
    (request) => {
      switch (new URL(request.url).pathname) {
        case "/api/v1/auth/me":
          return Promise.resolve(Response.json({ user, grants: [{ permission: "apps:read" }] }));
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
  return readHealth(session, user.id, new AbortController().signal);
}

void test("a live listener can report a failed Swarm and still return scoped findings", async () => {
  const probe: Transport = (request, init) => {
    assert.equal(request.url, `${origin}/health`);
    assert.equal(request.headers.has("Authorization"), false);
    assert.equal(init.credentials, "omit");
    assert.equal(init.redirect, "error");
    return Promise.resolve(Response.json({ status: "ok" }));
  };
  assert.ok(await liveness(origin, probe, new AbortController().signal));
  const failed = { ...check, ready: false, swarm: { status: "failed", message: "No manager" } };
  const result = await read(
    Response.json({ data: failed }, { status: 503 }),
    Response.json({ data: sample.overview }),
  );
  assert.deepEqual(result.dependencies.data, failed);
  assert.deepEqual(result.applications.data?.problems, sample.overview.problems);
});

void test("ingress failure, denied reads and a revoked session remain separate", async () => {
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

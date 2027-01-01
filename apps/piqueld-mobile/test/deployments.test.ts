import assert from "node:assert/strict";
import { test } from "node:test";

import { dashboard, deploymentId, inspect, history as readHistory } from "../src/deployments.ts";
import { failureSummary } from "../src/deploymentStatus.ts";
import { sample, sampleDeployments } from "../src/sample.ts";
import { daemon, readInstallation, ResourceUnavailable } from "../src/session.ts";

const origin = "https://one.example:8443";
const environment = sample.applications.find((app) => app.name === "search")?.environments[0];
assert.ok(environment !== undefined);
const [failed, previous] = sampleDeployments(environment);
assert.ok(failed !== undefined && previous !== undefined);
const { operation } = failed;
const signal = new AbortController().signal;
const history = `/api/v1/environments/${environment.id}/deployments`;

function fakeDaemon(reply: (request: Request) => Response) {
  return daemon(origin, (request) => Promise.resolve(reply(request)));
}

await test("only deployment findings and deploy operations open a specific revision", () => {
  const problem = sample.overview.problems.find((item) => item.kind === "deployment_failed");
  const [change] = sample.overview.active;
  assert.ok(problem !== undefined && change !== undefined);
  assert.equal(deploymentId(problem), operation.id);
  assert.equal(deploymentId({ ...problem, operation_id: null }), undefined);
  assert.equal(deploymentId({ ...problem, kind: "environment_failed" }), undefined);
  assert.equal(deploymentId({ ...problem, kind: "long_running" }), undefined);
  assert.equal(deploymentId(change), change.operation_id);
  assert.equal(deploymentId({ ...change, kind: "delete" }), undefined);
});

await test("a preview omitted from application summaries opens under its own application", async () => {
  const selection = { application: environment.application_id, environment: "env-preview" };
  const preview = { ...environment, id: selection.environment, kind: { type: "preview" } };
  const client = fakeDaemon((request) => {
    const path = new URL(request.url).pathname;
    if (path === "/api/v1/auth/me") return Response.json({ user: { id: "1", username: "ada" } });
    if (path === "/api/v1/applications")
      return Response.json({ data: { items: [{ id: selection.application, environments: [] }] } });
    if (path === "/api/v1/environments/env-preview") return Response.json({ data: preview });
    assert.equal(path, "/api/v1/environments/env-preview/status");
    return Response.json({ data: { environment_id: preview.id } });
  });
  const read = async () =>
    (await readInstallation(client, "1", signal, selection)).applications[0]?.environments[0];
  const selected = await read();
  assert.ok(selected !== undefined);
  assert.equal(
    dashboard(origin, selection.application, selected),
    `${origin}/dashboard/applications/app-search/previews/env-preview`,
  );
  preview.application_id = "app-billing";
  assert.equal(await read(), undefined);
});

await test("the selected deployment keeps the dashboard origin and excludes snapshot values and diagnostics", async () => {
  const calls: string[] = [];
  const client = fakeDaemon((request) => {
    const { pathname, searchParams } = new URL(request.url);
    calls.push(`${request.method} ${pathname}`);
    if (pathname === history) {
      assert.equal(searchParams.get("view"), "summary");
      return Response.json({ data: { items: [previous, failed] } });
    }
    if (pathname === `${history}/${operation.id}`) {
      return Response.json({
        data: {
          operation,
          current_target: true,
          variables: { "git.sha": failed.git_sha, other: "private" },
        },
      });
    }
    return Response.json({
      data: {
        operation,
        steps: [{ phase: "wait_for_service", state: "failed", diagnostic: { message: "private" } }],
      },
    });
  });
  const selected = (await readHistory(client, signal, environment.id)).items[1];
  assert.ok(selected !== undefined);
  const detail = await inspect(client, signal, environment.id, selected.operation.id);
  assert.equal(detail.git_sha, failed.git_sha);
  assert.equal(detail.steps?.[0]?.state, "failed");
  assert.match(failureSummary(detail.operation), /indexer/);
  assert.doesNotMatch(
    failureSummary({ ...operation, error_message: "Wait timed out.\nprivate output" }),
    /private/,
  );
  assert.ok(!JSON.stringify(detail).includes("private"));
  assert.deepEqual(calls, [
    `GET ${history}`,
    `GET ${history}/${operation.id}`,
    `GET /api/v1/operations/${operation.id}/timeline`,
  ]);
  assert.equal(
    dashboard(origin, environment.application_id, environment, operation.id),
    `${origin}/dashboard/applications/app-search/environments/app-search-production/deployments/${operation.id}`,
  );
});

await test("a missing timeline preserves the result, but revoked access never shows a snapshot", async () => {
  let status = 410;
  const client = fakeDaemon((request) => {
    if (request.url.endsWith("/timeline")) {
      return Response.json(
        { code: "unavailable", message: "private", request_id: "1" },
        { status },
      );
    }
    return Response.json({ data: { operation: previous.operation, variables: {} } });
  });
  const read = () => inspect(client, signal, environment.id, previous.operation.id);
  const detail = await read();
  assert.equal(detail.operation.state, "succeeded");
  assert.equal(detail.steps, undefined);
  assert.equal(detail.git_sha, null);
  status = 404;
  await assert.rejects(read(), ResourceUnavailable);
  status = 403;
  await assert.rejects(read(), ResourceUnavailable);
  await assert.rejects(
    inspect(client, signal, environment.id, operation.id),
    /unexpected deployment/,
  );
});

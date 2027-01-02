import assert from "node:assert/strict";
import type { Fixture } from "./fixture.ts";

/** Stand in for the dashboard's signed-in connections page and the GitHub creation form. */
export function githubDashboard(fixture: Fixture) {
  fixture.onDashboardSettings = (request, response) => {
    response.setHeader("Content-Type", "text/html");
    if (
      request.url !== "/dashboard/settings?tab=connections" ||
      request.headers.authorization !== undefined
    ) {
      response.writeHead(400).end("Unexpected dashboard handoff");
      return;
    }
    if (request.method === "GET") {
      response.end('<form method="post"><button>Create test app</button></form>');
      return;
    }
    if (request.method !== "POST" || request.headers.origin !== fixture.origin) {
      response.writeHead(403).end();
      return;
    }
    create(fixture).then(
      () => response.end("Test app connected"),
      (error: unknown) => response.writeHead(500).end(String(error)),
    );
  };
}

async function create({ admin, origin }: Fixture) {
  const form = await admin.POST("/api/v1/github/app/form", { body: { mode: "repositories" } });
  assert.ok(form.data !== undefined, JSON.stringify(form.error));
  const { url, manifest } = form.data.data;
  const destination = new URL(url);
  assert.equal(destination.origin, "https://github.com");
  assert.equal(destination.pathname, "/settings/apps/new");
  const state = destination.searchParams.get("state");
  assert.ok(state !== null && state !== "");
  const fields: unknown = JSON.parse(manifest);
  assert.partialDeepStrictEqual(fields, {
    redirect_url: origin + "/dashboard/settings",
    public: false,
  });
  const result = await admin.POST("/api/v1/github/app", { body: { code: "mobile", state } });
  assert.ok(result.data !== undefined, JSON.stringify(result.error));
}

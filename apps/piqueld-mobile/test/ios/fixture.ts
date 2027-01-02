import assert from "node:assert/strict";
import { text } from "node:stream/consumers";

import { RETURN_URI } from "../../src/signIn.ts";
import { Fixture } from "../fixture.ts";
import { runningService, until, withdraw } from "../lifecycle.ts";

/** Replace only the interactive approval page. The app still polls for its own session. */
const approval = `<!doctype html><meta name="viewport" content="width=device-width"><title>Test dashboard</title>
<button onclick="approve()">Approve test profile</button>
<script>
async function approve() {
  const result = await fetch(location.pathname, {method: "POST", body: location.href});
  if (result.ok) location.href = "${RETURN_URI}";
  else document.body.textContent = "Approval failed";
}
</script>`;

export async function startFixture(suite: string) {
  const fixtures: Fixture[] = [];
  const close = async () => {
    await Promise.all(fixtures.map((fixture) => fixture.close()));
  };
  try {
    const lifecycle = suite === "LifecycleTests";
    const alpha = await Fixture.start(
      lifecycle ? { env: { PIQUELD_PLAYWRIGHT_TERMINAL: "1" } } : {},
    );
    fixtures.push(alpha);
    const beta = lifecycle ? await Fixture.start({ name: "beta" }) : undefined;
    if (beta !== undefined) fixtures.push(beta);
    const environment: Record<string, string> = { PIQUELD_ALPHA: alpha.origin };
    if (beta !== undefined) {
      environment.PIQUELD_BETA = beta.origin;
      const { application, environment: env, deployment } = await runningService(alpha);
      environment.PIQUELD_LINK = `${alpha.origin}/dashboard/applications/${application.id}/environments/${env.id}/deployments/${deployment}`;
      await runningService(beta);
    }
    const key = crypto.randomUUID();
    environment.PIQUELD_CONTROL = `${(beta ?? alpha).origin}/dashboard/auth?${key}=`;
    async function bothCommands(kind: string) {
      const { data, error } = await alpha.admin.GET("/api/v1/events", {
        params: { query: { descending: true, limit: 50 } },
      });
      assert.ok(data !== undefined, JSON.stringify(error));
      return data.data.items.filter((event) => event.kind === kind).length === 2;
    }

    async function control(action: string) {
      if (suite === "WritesTests" && action.startsWith("writes/")) {
        const { writes } = await import("./writes.ts");
        return writes(alpha, action.slice("writes/".length));
      }
      assert.ok(beta !== undefined);
      switch (action) {
        case "disconnect":
          alpha.disconnect();
          break;
        case "connect":
          alpha.connect();
          break;
        case "withdraw":
          await withdraw(beta);
          break;
        case "idle":
          await until("all connections to close", () =>
            fixtures.every((f) => f.activeStreams === 0 && f.activeTerminals === 0),
          );
          break;
        case "following":
          await until("one live log stream", () => alpha.activeStreams === 1);
          break;
        case "terminals":
          await until(
            "both shells to start",
            () => alpha.activeTerminals === 2 && bothCommands("command_started"),
          );
          break;
        case "finished":
          await until("both commands to finish", () => bothCommands("command_finished"));
          break;
        default:
          throw new Error("Unknown fixture action");
      }
      return "ok";
    }
    for (const fixture of fixtures) {
      fixture.onDashboardAuth = (request, response) => {
        response.setHeader("Cache-Control", "no-store");
        const action = new URL(request.url ?? "/", fixture.origin).searchParams.get(key);
        async function handle() {
          if (action !== null) return control(action);
          if (request.method === "GET") {
            response.setHeader("Content-Type", "text/html");
            return approval;
          }
          assert.equal(request.method, "POST");
          assert.equal(request.headers.origin, fixture.origin);
          await fixture.approve(await text(request), fixture === alpha ? "ada" : "ben");
          return "ok";
        }
        handle().then(
          (body) => response.end(body),
          () => response.writeHead(500).end("Fixture action failed"),
        );
      };
    }
    return { caFiles: fixtures.map((fixture) => fixture.caFile), environment, close };
  } catch (error) {
    await close();
    throw error;
  }
}

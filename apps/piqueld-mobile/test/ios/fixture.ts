import assert from "node:assert/strict";
import { text } from "node:stream/consumers";

import { RETURN_URI } from "../../src/signIn.ts";
import { Fixture } from "../fixture.ts";
import { writes } from "./writes.ts";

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
  assert.equal(suite, "WritesTests");
  const fixture = await Fixture.start();
  const key = crypto.randomUUID();
  const environment = {
    PIQUELD_ALPHA: fixture.origin,
    PIQUELD_CONTROL: `${fixture.origin}/dashboard/auth?${key}=`,
  };
  fixture.onDashboardAuth = (request, response) => {
    response.setHeader("Cache-Control", "no-store");
    const action = new URL(request.url ?? "/", fixture.origin).searchParams.get(key);
    async function handle() {
      if (action !== null) {
        assert.ok(action.startsWith("writes/"));
        return writes(fixture, action.slice("writes/".length));
      }
      if (request.method === "GET") {
        response.setHeader("Content-Type", "text/html");
        return approval;
      }
      assert.equal(request.method, "POST");
      assert.equal(request.headers.origin, fixture.origin);
      await fixture.approve(await text(request), "ada");
      return "ok";
    }
    handle().then(
      (body) => response.end(body),
      () => response.writeHead(500).end("Fixture action failed"),
    );
  };
  return { caFiles: [fixture.caFile], environment, close: () => fixture.close() };
}

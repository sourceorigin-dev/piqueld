import assert from "node:assert/strict";
import { test } from "node:test";

import { followLogs } from "../src/follow.ts";
import { daemon, PermissionDenied } from "../src/session.ts";

await test("following resumes a filtered stream across split UTF-8 and stops at access loss", async () => {
  const after = "2027-01-01T01:00:00.000000000Z";
  const line = {
    timestamp: "2027-01-01T01:00:01.000000000Z",
    service: "api",
    task_id: "one",
    stream: "stderr",
    message: "café",
  };
  const event = `event: log\nid: ${line.timestamp}\ndata: ${JSON.stringify(line)}\n\n`;
  const encoded = new TextEncoder().encode(
    `: keep-alive\r\n\r\n${event}event: access_ended\ndata: {}\n\n${event}`,
  );
  const client = daemon("https://one.example", (request) => {
    const url = new URL(request.url);
    assert.equal(url.searchParams.get("after"), after);
    assert.equal(url.searchParams.get("service"), "api");
    assert.equal(url.searchParams.get("stream"), "stderr");
    const body = new ReadableStream<Uint8Array>({
      start(controller) {
        for (const byte of encoded) controller.enqueue(Uint8Array.of(byte));
        controller.close();
      },
    });
    return Promise.resolve(
      new Response(body, { headers: { "Content-Type": "text/event-stream" } }),
    );
  });
  const output: unknown[] = [];
  await assert.rejects(
    followLogs(
      client,
      new AbortController().signal,
      "env-test",
      { service: "api", stream: "stderr" },
      after,
      (lines) => {
        output.push(...lines);
      },
    ),
    PermissionDenied,
  );
  assert.deepEqual(output, [line]);
});

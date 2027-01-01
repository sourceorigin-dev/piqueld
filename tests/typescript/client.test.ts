/**
 * `@piqueld/client` from a separate consumer: a typed read and mutation, and
 * each kind of failure, against a fake `fetch`.
 */

import assert from "node:assert/strict";
import { test } from "node:test";

import { createClient, settle, type Failure, type Schemas } from "@piqueld/client";

/** A fake daemon that answers every request with `answer`, recording them. */
class Daemon {
  readonly requests: Request[] = [];
  readonly #answer: (request: Request) => Response | Promise<Response>;

  constructor(answer: (request: Request) => Response | Promise<Response>) {
    this.#answer = answer;
  }

  /** A client that sends its requests here, signed in with `token`. */
  client(token = "token") {
    return createClient({
      baseUrl: "https://piqueld.test",
      fetch: async (request) => {
        this.requests.push(request);
        return this.#answer(request);
      },
      authorization: () => `Bearer ${token}`,
    });
  }

  /** The one request the daemon received. */
  get request(): Request {
    const [request] = this.requests;
    assert.ok(request !== undefined && this.requests.length === 1);
    return request;
  }
}

const environment = {
  id: "env_1",
  application_id: "app_1",
  name: "my env",
  source: { type: "saved" },
  delete_intent: false,
  created_at_ms: 0,
  updated_at_ms: 0,
} satisfies Schemas["EnvironmentView"];

function json(status: number, body: unknown): Response {
  return Response.json(body, { status, headers: { "x-request-id": "req_1" } });
}

/** The failure `settle` makes of the daemon answering `response`. */
async function failure(response: Response): Promise<Failure> {
  const result = await settle(new Daemon(() => response).client().GET("/api/v1/system/readiness"));
  assert.ok(!result.ok);
  return result.failure;
}

await test("a typed read escapes its path, authorizes and keeps the request ID", async () => {
  const daemon = new Daemon(() => json(200, { data: environment }));
  const result = await settle(
    daemon.client().GET("/api/v1/environments/{id}", { params: { path: { id: "my env/1\\2" } } }),
  );
  assert.equal(daemon.request.url, "https://piqueld.test/api/v1/environments/my%20env%2F1%5C2");
  assert.equal(daemon.request.headers.get("Authorization"), "Bearer token");
  assert.ok(result.ok);
  const name: string = result.data.data.name;
  assert.equal(name, "my env");
  assert.equal(result.requestId, "req_1");
});

await test("a typed mutation sends its body, and a request's own header wins", async () => {
  const daemon = new Daemon(() => json(200, { data: { ...environment, name: "staging" } }));
  const result = await settle(
    daemon.client().POST("/api/v1/environments/{id}/rename", {
      params: { path: { id: "env_1" } },
      body: { name: "staging", expected_generation: 3 },
      headers: { Authorization: "Bearer other" },
    }),
  );
  assert.equal(daemon.request.method, "POST");
  assert.equal(daemon.request.headers.get("Authorization"), "Bearer other");
  assert.deepEqual(await daemon.request.json(), { name: "staging", expected_generation: 3 });
  assert.ok(result.ok);
  assert.equal(result.data.data.name, "staging");
});

await test("an error response keeps its code and request ID, and a 403 is a denial", async () => {
  const error = { code: "permission_denied", message: "no", request_id: "req_2" };
  assert.deepEqual(await failure(json(403, error)), { kind: "denied", status: 403, error });
  const busy = { code: "server_busy", message: "busy", request_id: "req_3" };
  assert.deepEqual(await failure(json(503, busy)), { kind: "api", status: 503, error: busy });
});

await test("the readiness 503 is not ready, with its status, unless it lacks one", async () => {
  const readiness = {
    ready: false,
    database: { status: "ready" },
    docker: { status: "failed", message: "Docker isn't running" },
    swarm: { status: "ready" },
  } satisfies Schemas["ReadinessStatus"];
  assert.deepEqual(await failure(json(503, { data: readiness })), {
    kind: "not_ready",
    status: 503,
    readiness,
    requestId: "req_1",
  });
  const partial = { data: { ready: false } };
  assert.deepEqual(await failure(json(503, partial)), {
    kind: "invalid_response",
    status: 503,
    body: partial,
    requestId: "req_1",
  });
});

await test("a response that isn't the API's is invalid, with its status and request ID", async () => {
  assert.deepEqual(await failure(new Response("<html>Bad gateway</html>", { status: 502 })), {
    kind: "invalid_response",
    status: 502,
    body: "<html>Bad gateway</html>",
    requestId: undefined,
  });
  const headers = { "x-request-id": "req_4" };
  for (const body of ["<html>Sign in</html>", ""]) {
    assert.deepEqual(await failure(new Response(body, { status: 200, headers })), {
      kind: "invalid_response",
      status: 200,
      body,
      requestId: "req_4",
    });
  }
});

await test("a body sent with another Content-Type goes as it is", async () => {
  const daemon = new Daemon(() => json(200, { data: {} }));
  await settle(
    daemon.client().PUT("/api/v1/applications/{id}/secrets/{name}", {
      params: { path: { id: "app_1", name: "TOKEN" }, header: { "X-Expected-Generation": 3 } },
      body: "abc",
      headers: { "Content-Type": "application/octet-stream" },
    }),
  );
  assert.equal(daemon.request.headers.get("Content-Type"), "application/octet-stream");
  assert.equal(await daemon.request.text(), "abc");
});

await test("a request aborted while its body arrives is cancelled with its reason", async () => {
  for (const [parseAs, status] of [
    ["json", 200],
    ["text", 200],
    ["stream", 500],
  ] as const) {
    const controller = new AbortController();
    const daemon = new Daemon((request) => {
      const body = new ReadableStream<Uint8Array>({
        start(stream) {
          stream.enqueue(new TextEncoder().encode('{"data":'));
          request.signal.addEventListener("abort", () => {
            stream.error(request.signal.reason);
          });
          controller.abort("signed out");
        },
      });
      return new Response(body, { status });
    });
    const result = await settle(
      daemon.client().GET("/api/v1/system/readiness", { signal: controller.signal, parseAs }),
    );
    assert.deepEqual(result, { ok: false, failure: { kind: "cancelled", reason: "signed out" } });
  }
});

await test("an aborted request is cancelled with its reason", async () => {
  const daemon = new Daemon(
    (request) =>
      new Promise((_, reject) => {
        const abort = () => {
          reject(new Error("Request aborted", { cause: request.signal.reason }));
        };
        if (request.signal.aborted) abort();
        else request.signal.addEventListener("abort", abort);
      }),
  );
  const controller = new AbortController();
  const pending = settle(
    daemon.client().GET("/api/v1/system/readiness", { signal: controller.signal }),
  );
  const signingIn = createClient({
    baseUrl: "https://piqueld.test",
    authorization: () => new Promise<never>(() => undefined),
  });
  const authorizing = settle(
    signingIn.GET("/api/v1/system/readiness", { signal: controller.signal }),
  );
  controller.abort("signed out");
  for (const result of [await pending, await authorizing]) {
    assert.deepEqual(result, { ok: false, failure: { kind: "cancelled", reason: "signed out" } });
  }
});

await test("a request that can't be sent is a transport failure", async () => {
  const cause = new TypeError("fetch failed");
  const result = await settle(
    new Daemon(() => Promise.reject(cause)).client().GET("/api/v1/system/readiness"),
  );
  assert.deepEqual(result, { ok: false, failure: { kind: "transport", cause } });
});

await test("a path parameter no URL can carry is refused before sending", async () => {
  const daemon = new Daemon(() => Response.json({}));
  const client = daemon.client();
  for (const id of ["", ".", ".."]) {
    const result = await settle(
      client.POST("/api/v1/environments/{id}/rename", {
        params: { path: { id } },
        body: { name: "staging", expected_generation: 3 },
      }),
    );
    assert.deepEqual(result, {
      ok: false,
      failure: { kind: "invalid_request", message: `"${id}" can't be a path parameter` },
    });
  }
  assert.equal(daemon.requests.length, 0);
});

/** Calls that must not type-check; never run. */
export async function missingPathParameters(client: ReturnType<typeof createClient>) {
  // @ts-expect-error -- getEnvironment's path needs its id.
  await client.GET("/api/v1/environments/{id}");
  // @ts-expect-error -- the path parameters must hold id.
  await client.GET("/api/v1/environments/{id}", { params: { path: {} } });
}

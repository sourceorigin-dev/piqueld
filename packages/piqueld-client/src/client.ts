import createFetchClient, { type Client as FetchClient } from "openapi-fetch";

import type { components, paths } from "./generated/openapi.ts";
import { fillPath } from "./paths.ts";

/** The structured error a failed API request returns. */
export type ErrorBody = components["schemas"]["ErrorBody"];

/** Whether the daemon can deploy, which its readiness endpoint reports. */
export type ReadinessStatus = components["schemas"]["ReadinessStatus"];

/**
 * A typed client for the daemon's API, from `openapi-fetch`. `GET`, `POST`,
 * `PUT`, `PATCH` and `DELETE` take a path template from `paths` and its
 * parameters, which the types require, and accept a `signal` and `headers`.
 * Pass a call to `settle` for a `Result`.
 */
export type Client = FetchClient<paths>;

/** How `createClient` reaches the daemon. */
export interface ClientOptions {
  /** The daemon's origin, such as `https://piqueld.example.ts.net`. */
  baseUrl: string;
  /** Sends each request; the global `fetch` by default. */
  fetch?: (request: Request) => Promise<Response>;
  /**
   * The `Authorization` header of each request that sets none, such as
   * `Bearer <token>`, read again for every request; `undefined` sends none.
   */
  authorization?: () => string | undefined | Promise<string | undefined>;
}

/** Why a request failed. */
export type Failure =
  /** The readiness endpoint's 503: the daemon can't deploy yet. */
  | { kind: "not_ready"; status: 503; readiness: ReadinessStatus; requestId: string | undefined }
  /** A 403: the caller may not do this, or must sign in with a passkey again. */
  | { kind: "denied"; status: 403; error: ErrorBody }
  /** Any other error response, with its stable `code` and `request_id`. */
  | { kind: "api"; status: number; error: ErrorBody }
  /** A response that isn't what the API returns, such as a proxy's error page. */
  | {
      kind: "invalid_response";
      status: number;
      body: unknown;
      requestId: string | undefined;
    }
  /** An invalid path parameter, such as `..`. The client sent no request. */
  | { kind: "invalid_request"; message: string }
  /** The request's `signal` aborted, with its reason. */
  | { kind: "cancelled"; reason: unknown }
  /** The request couldn't be sent, or its response read. */
  | { kind: "transport"; cause: unknown };

/** What `settle` makes of a request: its data, or why it failed. */
export type Result<Data> =
  | { ok: true; data: Data; status: number; requestId: string | undefined }
  | { ok: false; failure: Failure };

/** A request that failed before `openapi-fetch` could decode its response. */
class RequestFailure extends Error {
  readonly failure: Extract<
    Failure,
    { kind: "invalid_request" | "cancelled" | "transport" | "invalid_response" }
  >;

  constructor(failure: RequestFailure["failure"]) {
    super(failure.kind);
    this.failure = failure;
  }

  /** The failure of `request` when sending it or reading its response threw `error`. */
  static of(request: Request, error: unknown): RequestFailure {
    return new RequestFailure(
      request.signal.aborted
        ? { kind: "cancelled", reason: request.signal.reason }
        : { kind: "transport", cause: error },
    );
  }
}

/**
 * Sends `body` as JSON, or as it is when the request's own `Content-Type`
 * names another media type, such as `application/octet-stream` or
 * `application/toml`.
 */
function serializeBody(body: unknown, headers?: Headers): unknown {
  const type = headers?.get("Content-Type");
  return type === null || type === undefined || type.includes("json") ? JSON.stringify(body) : body;
}

/**
 * A client for the daemon at `options.baseUrl`. It escapes path parameters
 * as the Rust client does, and sets each request's `Authorization` from
 * `options.authorization`. A body is sent as JSON unless the request sets
 * another `Content-Type`. A response is read whole, so that aborting the
 * call while it arrives cancels it, except a successful response to a call
 * that sets `parseAs: "stream"`.
 *
 * ```ts
 * const client = createClient({ baseUrl, authorization: () => `Bearer ${token}` });
 * const result = await settle(client.GET("/api/v1/environments/{id}", { params: { path: { id } }, signal }));
 * ```
 */
export function createClient({ baseUrl, fetch, authorization }: ClientOptions): Client {
  const client = createFetchClient<paths>({
    baseUrl,
    pathSerializer(template, parameters) {
      try {
        return fillPath(template, parameters);
      } catch (error) {
        throw new RequestFailure({
          kind: "invalid_request",
          message: error instanceof Error ? error.message : String(error),
        });
      }
    },
    bodySerializer: serializeBody,
    ...(fetch === undefined ? {} : { fetch }),
  });
  client.use({
    async onRequest({ request }) {
      if (authorization === undefined || request.headers.has("Authorization")) return;
      const { signal } = request;
      let abort = (): void => undefined;
      const cancelled = new Promise<never>((_, reject) => {
        abort = () => {
          reject(RequestFailure.of(request, signal.reason));
        };
      });
      if (signal.aborted) abort();
      signal.addEventListener("abort", abort);
      let value: string | undefined;
      try {
        value = await Promise.race([cancelled, Promise.resolve().then(authorization)]);
      } catch (error) {
        throw RequestFailure.of(request, error);
      } finally {
        signal.removeEventListener("abort", abort);
      }
      if (value !== undefined) request.headers.set("Authorization", value);
    },
    async onResponse({ request, response, options }) {
      const { parseAs } = options;
      const { ok, status } = response;
      if ((ok && parseAs === "stream") || status === 204 || request.method === "HEAD") {
        return undefined;
      }
      let body: string | ArrayBuffer;
      try {
        body =
          ok && (parseAs === "blob" || parseAs === "arrayBuffer")
            ? await response.arrayBuffer()
            : await response.text();
      } catch (error) {
        throw RequestFailure.of(request, error);
      }
      if (ok && parseAs === "json" && typeof body === "string" && !isJson(body)) {
        throw new RequestFailure({
          kind: "invalid_response",
          status,
          body,
          requestId: response.headers.get("x-request-id") ?? undefined,
        });
      }
      const empty = typeof body === "string" ? body === "" : body.byteLength === 0;
      return new Response(empty ? null : body, response);
    },
    onError({ request, error }) {
      return RequestFailure.of(request, error);
    },
  });
  return client;
}

/**
 * The `Result` of `request`, a call of a `Client` method. It never rejects:
 * every failure becomes a `Failure`.
 */
export async function settle<
  Answer extends { data?: unknown; error?: unknown; response: Response },
>(request: Promise<Answer>): Promise<Result<Extract<Answer, { error?: never }>["data"]>> {
  let answer: Answer;
  try {
    answer = await request;
  } catch (error) {
    return {
      ok: false,
      failure:
        error instanceof RequestFailure ? error.failure : { kind: "transport", cause: error },
    };
  }
  const { response } = answer;
  const requestId = response.headers.get("x-request-id") ?? undefined;
  if (response.ok) {
    return { ok: true, data: answer.data, status: response.status, requestId };
  }
  return { ok: false, failure: refused(response.status, answer.error, requestId) };
}

/** Whether `body` is a JSON document. */
function isJson(body: string): boolean {
  try {
    JSON.parse(body);
    return true;
  } catch {
    return false;
  }
}

/** The `Failure` of an error response with `status` and `body`. */
function refused(status: number, body: unknown, requestId: string | undefined): Failure {
  if (isErrorBody(body)) {
    return status === 403
      ? { kind: "denied", status, error: body }
      : { kind: "api", status, error: body };
  }
  if (status === 503 && isReadiness(body)) {
    return { kind: "not_ready", status, readiness: body.data, requestId };
  }
  return { kind: "invalid_response", status, body, requestId };
}

/** Whether `body` is an `ErrorBody`. */
function isErrorBody(body: unknown): body is ErrorBody {
  return (
    typeof body === "object" &&
    body !== null &&
    "code" in body &&
    typeof body.code === "string" &&
    "message" in body &&
    typeof body.message === "string" &&
    "request_id" in body &&
    typeof body.request_id === "string"
  );
}

/**
 * Whether `body` is the readiness endpoint's envelope: its `ready` flag and
 * the status of each dependency it requires.
 */
export function isReadiness(body: unknown): body is { data: ReadinessStatus } {
  if (typeof body !== "object" || body === null || !("data" in body)) return false;
  const { data } = body;
  return (
    typeof data === "object" &&
    data !== null &&
    "ready" in data &&
    typeof data.ready === "boolean" &&
    "database" in data &&
    isDependency(data.database) &&
    "docker" in data &&
    isDependency(data.docker) &&
    "swarm" in data &&
    isDependency(data.swarm)
  );
}

/** Whether `status` is a dependency's status: `ready`, or `failed` with a message. */
function isDependency(status: unknown): boolean {
  if (typeof status !== "object" || status === null || !("status" in status)) return false;
  return (
    status.status === "ready" ||
    (status.status === "failed" && "message" in status && typeof status.message === "string")
  );
}

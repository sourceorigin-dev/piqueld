import {
  createClient,
  settle,
  type Client,
  type Failure,
  type Result,
  type Schemas,
} from "@piqueld/client";

export type Transport = (request: Request, init: RequestInit) => Promise<Response>;

export interface Installation {
  overview: Schemas["Overview"] | undefined;
  applications: Schemas["ApplicationSummary"][];
}

export interface Login {
  origin: string;
  account: Pick<Schemas["User"], "id" | "username">;
  token: string;
}

/** Apply the same timeout and transport policy to the API and public liveness probe. */
export function send(fetch: Transport, request: Request): Promise<Response> {
  return fetch(request, {
    redirect: "error",
    credentials: "omit",
    cache: "no-store",
    signal: AbortSignal.any([request.signal, AbortSignal.timeout(30_000)]),
  });
}

/** All device approval and session requests use the same transport policy. */
export function daemon(origin: string, fetch: Transport, token?: string): Client {
  return createClient({
    baseUrl: origin,
    authorization: () => (token === undefined ? undefined : `Bearer ${token}`),
    fetch: (request) => send(fetch, request),
  });
}

/** Reject an empty or non-object JSON reply before using the generated fields. */
export function responseObject<T>(value: T): T | undefined {
  return typeof value === "object" && value !== null && !Array.isArray(value) ? value : undefined;
}

/** Read the data object of an enveloped API reply. */
export function envelope<T>(reply: { data: T }): T | undefined {
  return responseObject(responseObject(reply)?.data);
}

/** What the app shows for a request that failed to reach the daemon or was refused. */
export function describe(failure: Failure): string {
  switch (failure.kind) {
    case "denied":
    case "api":
      return failure.error.message;
    case "not_ready":
      return "The daemon isn't ready yet. Try again in a moment.";
    case "invalid_response":
      return `Something other than piqueld answered with status ${String(failure.status)}. Check the address.`;
    case "cancelled":
      return "The request was cancelled.";
    case "transport":
      return "Can't reach this address. Check that Tailscale is connected and the address is right.";
  }
}

export class SessionExpired extends Error {}
export class Unreachable extends Error {}
export class PermissionDenied extends Error {}

function unauthorized(error: Failure): boolean {
  return error.kind === "api" && error.status === 401;
}

export function failure(error: Failure): Error {
  if (error.kind === "transport") return new Unreachable(describe(error));
  if (error.kind === "denied") return new PermissionDenied(describe(error));
  return unauthorized(error)
    ? new SessionExpired("This session expired or was revoked. Sign in again.")
    : new Error(describe(error));
}

/** Verify the account that owns this session before reading its data. */
export async function readAccount(session: Client, accountId: string, signal: AbortSignal) {
  const me = await settle(session.GET("/api/v1/auth/me", { signal }));
  if (!me.ok) throw failure(me.failure);
  if (
    responseObject(me.data) === undefined ||
    !("user" in me.data) ||
    typeof responseObject(me.data.user)?.id !== "string" ||
    me.data.user.id === "" ||
    typeof me.data.user.username !== "string"
  ) {
    throw new Error("The dashboard sent an invalid account. Try again.");
  }
  if (me.data.user.id !== accountId) {
    throw new SessionExpired("The session doesn't match the approved account. Sign in again.");
  }
  signal.throwIfAborted();
  const { id, username } = me.data.user;
  return { id, username };
}

export function readOverview(session: Client, signal: AbortSignal) {
  return settle(session.GET("/api/v1/overview", { signal }));
}

export function overviewData(overview: Result<Schemas["Envelope_Overview"]>) {
  if (!overview.ok) {
    if (overview.failure.kind === "denied" && overview.failure.error.code === "permission_denied")
      return undefined;
    throw failure(overview.failure);
  }
  const data = envelope(overview.data);
  if (!Array.isArray(data?.problems) || !Array.isArray(data.active)) {
    throw new Error("The dashboard sent an invalid overview.");
  }
  return data;
}

/** Read the installation only after verifying the account that owns this session. */
export async function readInstallation(session: Client, accountId: string, signal: AbortSignal) {
  const account = await readAccount(session, accountId, signal);
  const [overview, applications] = await Promise.all([
    readOverview(session, signal),
    listApplications(session, signal),
  ]);
  signal.throwIfAborted();
  if (!overview.ok && unauthorized(overview.failure)) throw failure(overview.failure);
  if (!applications.ok) throw failure(applications.failure);
  return { account, overview: overviewData(overview), applications: applications.data };
}

/** Every application `session` may read, page by page. */
async function listApplications(
  session: Client,
  signal: AbortSignal,
): Promise<Result<Schemas["ApplicationSummary"][]>> {
  const items: Schemas["ApplicationSummary"][] = [];
  const seen = new Set<string>();
  let cursor: string | undefined;
  for (;;) {
    signal.throwIfAborted();
    const page = await settle(
      session.GET("/api/v1/applications", {
        params: { query: cursor === undefined ? {} : { cursor } },
        signal,
      }),
    );
    if (!page.ok) return page;
    const data = envelope(page.data);
    cursor = data?.next_cursor ?? undefined;
    if (!Array.isArray(data?.items) || (cursor !== undefined && seen.has(cursor))) {
      return {
        ok: false,
        failure: {
          kind: "invalid_response",
          status: page.status,
          body: page.data,
          requestId: page.requestId,
        },
      };
    }
    items.push(...data.items);
    if (cursor === undefined) return { ...page, data: items };
    seen.add(cursor);
  }
}

/** Whether the daemon confirmed logout or already rejected the credential. */
export async function revoke(session: Client): Promise<boolean> {
  const result = await settle(session.POST("/api/v1/auth/logout"));
  return result.ok ? responseObject(result.data) !== undefined : unauthorized(result.failure);
}

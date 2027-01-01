import {
  createClient,
  settle,
  type Client,
  type Failure,
  type Result,
  type Schemas,
} from "@piqueld/client";

import { isRecord } from "./json.ts";

export type Transport = (request: Request, init: RequestInit) => Promise<Response>;

export interface Installation {
  grants?: Schemas["Grants"];
  applications: Schemas["ApplicationSummary"][];
}

export interface Login {
  origin: string;
  account: Pick<Schemas["User"], "id" | "username">;
  token: string;
}

/** Apply the same timeout and transport policy to the API and public liveness probe. */
export function send(fetch: Transport | undefined, request: Request): Promise<Response> {
  const stream = request.headers.get("Accept") === "text/event-stream";
  const opening = new AbortController();
  const timer = stream
    ? setTimeout(() => {
        opening.abort();
      }, 30000)
    : undefined;
  return (fetch ?? globalThis.fetch)(request, {
    redirect: "error",
    credentials: "omit",
    cache: "no-store",
    signal: AbortSignal.any([
      request.signal,
      stream ? opening.signal : AbortSignal.timeout(30_000),
    ]),
  }).finally(() => {
    if (timer !== undefined) clearTimeout(timer);
  });
}

/** All device approval and session requests use the same transport policy. */
export function daemon(origin: string, fetch: Transport | undefined, token?: string): Client {
  return createClient({
    baseUrl: origin,
    authorization: () => (token === undefined ? undefined : `Bearer ${token}`),
    fetch: (request) => send(fetch, request),
  });
}

/** Reject an empty or non-object JSON reply before using the generated fields. */
export function responseObject<T>(value: T): T | undefined {
  return isRecord(value) ? value : undefined;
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
    case "invalid_request":
      return failure.message;
    case "invalid_response":
      return `Something other than piqueld answered with status ${String(failure.status)}. Check the address.`;
    case "cancelled":
      return "The request was cancelled.";
    case "transport":
      return "Can't reach this address. Check that Tailscale is connected and the address is right.";
  }
}

export class ResourceUnavailable extends Error {}

export function resourceFailure(error: Failure): Error {
  if (error.kind === "denied")
    return new ResourceUnavailable("You need apps:read access to this application.");
  if (error.kind === "api" && (error.status === 404 || error.status === 410)) {
    return new ResourceUnavailable(
      "This item was removed or is no longer visible to your account.",
    );
  }
  return failure(error);
}

export class SessionExpired extends Error {}
export class Unreachable extends Error {}
export class PermissionDenied extends Error {}

function unauthorized(error: Failure): boolean {
  return error.kind === "api" && error.status === 401;
}

export class ConfirmationRequired extends PermissionDenied {
  readonly action: Schemas["SensitiveAction"];
  constructor(action: Schemas["SensitiveAction"], message: string) {
    super(message);
    this.action = action;
  }
}

export function failure(error: Failure, action?: Schemas["SensitiveAction"]): Error {
  if (
    action !== undefined &&
    error.kind === "denied" &&
    error.error.code === "reauthentication_required"
  )
    return new ConfirmationRequired(action, describe(error));
  if (error.kind === "transport") return new Unreachable(describe(error));
  if (error.kind === "invalid_response" && error.status >= 502 && error.status <= 504)
    return new Unreachable("piqueld isn’t answering. It may be restarting.");
  if (error.kind === "denied") return new PermissionDenied(describe(error));
  return unauthorized(error)
    ? new SessionExpired("This session expired or was revoked. Sign in again.")
    : new Error(describe(error));
}

/** Verify the account that owns this session before reading its data. */
async function identity(session: Client, accountId: string, signal: AbortSignal) {
  const me = await settle(session.GET("/api/v1/auth/me", { signal }));
  signal.throwIfAborted();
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
  const { id, username } = me.data.user;
  return { account: { id, username }, grants: Array.isArray(me.data.grants) ? me.data.grants : [] };
}

export async function readAccount(session: Client, accountId: string, signal: AbortSignal) {
  return (await identity(session, accountId, signal)).account;
}

export interface Selection {
  application: string;
  environment: string;
}

/** Verify the account and read its visible applications, including the selected preview. */
export async function readInstallation(
  session: Client,
  accountId: string,
  signal: AbortSignal,
  selection?: Selection,
) {
  const [{ account, grants }, applications] = await Promise.all([
    identity(session, accountId, signal),
    listApplications(session, signal),
  ]);
  signal.throwIfAborted();
  if (!applications.ok) throw failure(applications.failure);
  if (selection !== undefined) {
    const app = applications.data.find((item) => item.id === selection.application);
    if (app !== undefined && !app.environments.some((env) => env.id === selection.environment)) {
      const preview = await readPreview(session, selection, signal);
      if (preview !== undefined) app.environments.push(preview);
    }
  }
  return { account, grants, applications: applications.data };
}

export async function readPreview(
  session: Client,
  { application, environment }: Selection,
  signal: AbortSignal,
) {
  const options = { params: { path: { id: environment } }, signal };
  const [detail, state] = await Promise.all([
    settle(session.GET("/api/v1/environments/{id}", options)),
    settle(session.GET("/api/v1/environments/{id}/status", options)),
  ]);
  signal.throwIfAborted();
  const preview = selectedData(detail);
  const status = selectedData(state);
  if (
    preview?.id !== environment ||
    preview.application_id !== application ||
    preview.kind?.type !== "preview" ||
    status?.environment_id !== environment
  )
    return undefined;
  return { ...preview, status };
}

function selectedData<T>(result: Result<{ data: T }>) {
  if (result.ok) return envelope(result.data);
  const error = result.failure;
  if (
    error.kind === "api" &&
    (error.status === 404 || error.error.code === "environment_id_invalid")
  )
    return undefined;
  throw failure(error);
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

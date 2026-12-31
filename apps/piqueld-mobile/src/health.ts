import { isReadiness, settle, type Client, type ReadinessStatus } from "@piqueld/client";

import {
  envelope,
  failure,
  PermissionDenied,
  readAccount,
  send,
  SessionExpired,
  Unreachable,
  type Transport,
} from "./session.ts";

/** Subscribe only while the overview is in front. Resubscribing starts a fresh check. */
export const polling = {
  refetchOnMount: "always",
  refetchInterval: 30_000,
  staleTime: 60_000,
} as const;

/** The unversioned probe is public and outside the daemon's OpenAPI document. */
export async function liveness(origin: string, fetch: Transport, signal: AbortSignal) {
  const response = await send(fetch, new Request(`${origin}/health`, { signal }));
  if (response.status !== 200) return false;
  const body: unknown = await response.json().catch((error: unknown) => {
    if (error instanceof SyntaxError) return undefined;
    throw error;
  });
  return typeof body === "object" && body !== null && "status" in body && body.status === "ok";
}

async function readiness(session: Client, signal: AbortSignal): Promise<ReadinessStatus> {
  const reply = await settle(session.GET("/api/v1/system/readiness", { signal }));
  if (!reply.ok) {
    if (reply.failure.kind === "not_ready") return reply.failure.readiness;
    throw failure(reply.failure);
  }
  if (!isReadiness(reply.data)) throw new Error("The dashboard sent an invalid readiness check.");
  return reply.data.data;
}

async function readOverview(session: Client, signal: AbortSignal) {
  const overview = await settle(session.GET("/api/v1/overview", { signal }));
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

export function unavailable(error: unknown) {
  if (error instanceof PermissionDenied) return "Permission denied";
  if (error instanceof Unreachable) return "Unreachable";
  return "Unavailable";
}

/** Keep other observations visible when one check fails, unless the login expired. */
async function observe<T>(request: Promise<T>) {
  try {
    return { data: await request };
  } catch (error) {
    if (error instanceof SessionExpired) throw error;
    return { error: error instanceof Error ? error : new Error("Couldn’t read this check.") };
  }
}

export async function readHealth(session: Client, accountId: string, signal: AbortSignal) {
  const account = await readAccount(session, accountId, signal);
  const [dependencies, applications] = await Promise.all([
    observe(readiness(session, signal)),
    observe(readOverview(session, signal)),
  ]);
  signal.throwIfAborted();
  if (dependencies.error !== undefined && applications.error !== undefined)
    throw dependencies.error;
  return { account, dependencies, applications };
}

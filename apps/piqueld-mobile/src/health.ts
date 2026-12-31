import { settle, type Client, type ReadinessStatus } from "@piqueld/client";

import {
  envelope,
  failure,
  overviewData,
  PermissionDenied,
  readAccount,
  readOverview,
  responseObject,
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
  const data = envelope(reply.data);
  if (
    typeof data?.ready !== "boolean" ||
    ![data.database, data.docker, data.swarm]
      .map(responseObject)
      .every(
        (check) =>
          check?.status === "ready" ||
          (check?.status === "failed" && typeof check.message === "string"),
      )
  )
    throw new Error("The dashboard sent an invalid readiness check.");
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
    return {
      error: unavailable(error),
      detail: error instanceof Error ? error.message : "Couldn’t read this check.",
    };
  }
}

export async function readHealth(session: Client, accountId: string, signal: AbortSignal) {
  const account = await readAccount(session, accountId, signal);
  const [dependencies, applications] = await Promise.all([
    observe(readiness(session, signal)),
    observe(readOverview(session, signal).then(overviewData)),
  ]);
  return { account, dependencies, applications };
}

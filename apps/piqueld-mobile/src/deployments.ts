import { settle, type Client, type Schemas } from "@piqueld/client";

import { optionalText } from "./deploymentStatus.ts";
import { envelope, resourceFailure, responseObject } from "./session.ts";

type Environment = Schemas["EnvironmentSummary"];
type Operation = Schemas["Operation"];
type Deployment = Pick<
  Schemas["DeploymentSummary"],
  "operation" | "git_sha" | "current_target" | "origin" | "release"
>;
export interface DeploymentPage {
  items: Deployment[];
  next_cursor?: string | null;
}
export const deploymentLimit = 10;
export type Step = Pick<
  Schemas["Step"],
  | "phase"
  | "resource"
  | "state"
  | "started_at_ms"
  | "finished_at_ms"
  | "retries"
  | "wait_reason"
  | "slow"
>;
export type Detail = Deployment & {
  succeeded?: boolean;
  steps: Step[] | undefined;
};

/** A browser destination on the selected dashboard, with no mobile session attached. */
export function dashboard(
  origin: string,
  application?: string,
  environment?: Environment,
  deployment?: string,
): string {
  let link = `${origin}/dashboard/applications`;
  if (application === undefined) return link;
  link += `/${encodeURIComponent(application)}`;
  if (environment === undefined) return link;
  const collection = environment.kind?.type === "preview" ? "previews" : "environments";
  link += `/${collection}/${encodeURIComponent(environment.id)}`;
  return deployment === undefined ? link : `${link}/deployments/${encodeURIComponent(deployment)}`;
}

export function validDeploymentId(id: unknown): id is string {
  return typeof id === "string" && /^[\w-]+$/.test(id);
}

/** Only deployments have a detail screen. A long-running operation can also be a deletion. */
export function deploymentId(item: Schemas["Problem"] | Schemas["ActiveChange"]) {
  const deployment =
    item.kind === "deployment_failed" || item.kind === "apply" || item.kind === "refresh";
  return deployment && validDeploymentId(item.operation_id) ? item.operation_id : undefined;
}

function checkOperation(operation: Operation, environment: string, id?: string): void {
  if (
    responseObject(operation)?.environment_id !== environment ||
    !validDeploymentId(operation.id) ||
    (id !== undefined && operation.id !== id) ||
    operation.kind === "delete"
  ) {
    throw new Error("The dashboard returned an unexpected deployment.");
  }
}

function revision(item: Schemas["DeploymentSummary"] | Schemas["DeploymentView"]) {
  const sha = "variables" in item ? responseObject(item.variables)?.["git.sha"] : item.git_sha;
  return {
    current_target: item.current_target,
    origin: item.origin ?? { type: "build" as const },
    succeeded: typeof item.succeeded_at_ms === "number",
    release: optionalText(item.release),
    git_sha: optionalText(sha),
  };
}

/** Read a page of deployments without loading their manifests. */
export async function history(
  client: Client,
  signal: AbortSignal,
  environment: string,
  cursor?: string,
): Promise<DeploymentPage> {
  const page = await settle(
    client.GET("/api/v1/environments/{id}/deployments", {
      params: {
        path: { id: environment },
        query: {
          view: "summary",
          limit: deploymentLimit,
          ...(cursor === undefined ? {} : { cursor }),
        },
      },
      signal,
    }),
  );
  if (!page.ok) throw resourceFailure(page.failure);
  const data = envelope(page.data);
  const items = data?.items;
  if (!Array.isArray(items)) throw new Error("The dashboard returned an invalid deployment list.");
  return {
    next_cursor: data?.next_cursor ?? null,
    items: items.map((item) => {
      if (responseObject(item) === undefined)
        throw new Error("The dashboard returned an invalid deployment.");
      checkOperation(item.operation, environment);
      return { operation: item.operation, ...revision(item) };
    }),
  };
}

/** Fetch a deployment and check its identity before projecting it for display. */
export async function snapshot(
  client: Client,
  signal: AbortSignal,
  environment: string,
  deployment: string,
) {
  const snapshot = await settle(
    client.GET("/api/v1/environments/{id}/deployments/{deployment}", {
      params: { path: { id: environment, deployment } },
      signal,
    }),
  );
  if (!snapshot.ok) throw resourceFailure(snapshot.failure);
  const data = envelope(snapshot.data);
  if (data === undefined) throw new Error("The dashboard returned an invalid deployment.");
  checkOperation(data.operation, environment, deployment);
  return data;
}

/** Read the exact deployment and keep only its revision, result and steps. */
export async function inspect(
  client: Client,
  signal: AbortSignal,
  environment: string,
  deployment: string,
): Promise<Detail> {
  const data = await snapshot(client, signal, environment, deployment);
  signal.throwIfAborted();
  const timeline = await settle(
    client.GET("/api/v1/operations/{id}/timeline", {
      params: { path: { id: deployment } },
      signal,
    }),
  );
  if (!timeline.ok) {
    if (
      timeline.failure.kind === "api" &&
      (timeline.failure.status === 410 || timeline.failure.error.code === "endpoint_not_found")
    ) {
      return { ...revision(data), operation: data.operation, steps: undefined };
    }
    throw resourceFailure(timeline.failure);
  }
  const progress = envelope(timeline.data);
  if (!Array.isArray(progress?.steps))
    throw new Error("The dashboard returned an invalid timeline.");
  checkOperation(progress.operation, environment, deployment);
  return {
    ...revision(data),
    operation: progress.operation,
    steps: progress.steps.map((step) => {
      if (typeof responseObject(step)?.phase !== "string" || typeof step.state !== "string")
        throw new Error("The dashboard returned an invalid deployment step.");
      const { phase, state, resource, started_at_ms, finished_at_ms, retries, wait_reason, slow } =
        step;
      return {
        phase,
        state,
        resource: optionalText(resource),
        started_at_ms: started_at_ms ?? null,
        finished_at_ms: finished_at_ms ?? null,
        retries: retries ?? 0,
        wait_reason: wait_reason ?? null,
        slow: slow ?? false,
      };
    }),
  };
}

export async function attempts(client: Client, signal: AbortSignal, operation: Operation) {
  const result = await settle(
    client.GET("/api/v1/environments/{id}/deployments/{deployment}/attempts", {
      params: { path: { id: operation.environment_id, deployment: operation.id } },
      signal,
    }),
  );
  if (!result.ok) throw resourceFailure(result.failure);
  const items = envelope(result.data)?.items;
  if (!Array.isArray(items)) throw new Error("The dashboard returned invalid attempts.");
  for (const item of items) checkOperation(item, operation.environment_id, operation.id);
  return items.filter((item) => item.attempt < operation.attempt);
}

import { settle, type Client } from "@piqueld/client";

import { permitted } from "./commands.ts";
import { validDeploymentId } from "./deployments.ts";
import { envelope, failure, type Installation } from "./session.ts";

export type Change =
  | { branch: string; slot?: string }
  | { prune: string[] }
  | { id: string; action: "Delete" | "Redeploy" | { restore: string } };

export function deletingPreview(action: Change) {
  return "prune" in action || ("id" in action && action.action === "Delete");
}

export async function changePreview(
  client: Client,
  current: Installation,
  application: string,
  action: Change,
  key: string,
  signal: AbortSignal,
) {
  if (
    !permitted(
      current,
      application,
      deletingPreview(action) ? "previews:delete" : "previews:deploy",
    ) ||
    !current.applications.some((app) => app.id === application && !app.delete_intent)
  )
    throw new Error("Check the application and your preview access.");
  const path = { id: application };
  const header = { "Idempotency-Key": key };
  if ("prune" in action) {
    const result = await settle(
      client.POST("/api/v1/applications/{id}/previews/prune", {
        signal,
        params: { path },
        body: { previews: action.prune },
      }),
    );
    if (!result.ok) throw failure(result.failure);
    const deleted = result.data.data;
    if (!Array.isArray(deleted)) throw new Error("Check previews before pruning again.");
    return { count: deleted.length };
  }
  if ("branch" in action) {
    const result = await settle(
      client.POST("/api/v1/applications/{id}/previews", {
        signal,
        params: { path, header },
        body: action,
      }),
    );
    if (!result.ok) throw failure(result.failure);
    const data = envelope(result.data);
    if (
      data?.preview.application_id !== application ||
      data.preview.kind?.type !== "preview" ||
      data.preview.kind.branch !== action.branch ||
      (data.preview.kind.slot ?? undefined) !== action.slot ||
      data.operation.environment_id !== data.preview.id
    )
      throw new Error("Check the preview list before trying again.");
    return { id: data.preview.id };
  }
  const params = { path: { id: action.id }, header };
  const result = await settle(
    action.action === "Delete"
      ? client.DELETE("/api/v1/previews/{id}", { signal, params })
      : action.action === "Redeploy"
        ? client.POST("/api/v1/previews/{id}/deploy", { signal, params })
        : client.POST("/api/v1/previews/{id}/restore", {
            signal,
            params,
            body: { deployment: action.action.restore },
          }),
  );
  if (!result.ok) throw failure(result.failure);
  const data = envelope(result.data);
  if (data?.environment_id !== action.id || !validDeploymentId(data.operation_id))
    throw new Error("Check preview history before trying again.");
  return action.action === "Delete"
    ? { deleted: true }
    : { id: action.id, operation: data.operation_id };
}

import { settle, type Client, type Schemas } from "@piqueld/client";
import { permitted } from "./commands.ts";
import { envelope, failure, type Installation } from "./session.ts";

export type Revision = Pick<Schemas["ApplicationSummary"], "id" | "generation" | "name">;
export interface Document {
  base?: Revision;
  text: string;
}
export interface Review {
  fields: Schemas["ManifestChange"][];
  environments: Schemas["EnvironmentChange"][];
  issues: Schemas["PlanDiagnostic"][];
  rollouts: Schemas["ServiceRolloutView"][];
  coverage?: Schemas["RuntimeCoverage"] | undefined;
  baseline: string;
}
type Options = { environment?: string } | { key: string; remove?: string[] };

export async function manifest(
  client: Client,
  current: Installation,
  draft: Document,
  signal: AbortSignal,
  action: Options = {},
) {
  const { base, text } = draft;
  const app = current.applications.find((item) => item.id === base?.id);
  if (
    base !== undefined &&
    (app === undefined ||
      app.delete_intent ||
      app.generation !== base.generation ||
      app.name !== base.name)
  )
    throw new Error("The saved revision changed. Copy your edits before reopening the manifest.");
  if (!permitted(current, base?.id, base === undefined ? "apps:create" : "apps:write"))
    throw new Error("You no longer have permission to save this manifest.");
  const headers = { "Content-Type": "application/toml" };
  const header = {
    "X-Expected-Generation": base?.generation ?? 0,
    ...(base === undefined ? {} : { "X-Expected-Application-Id": base.id }),
  };
  const options = { signal, headers, body: text };
  if (!("key" in action)) {
    const query = action.environment === undefined ? {} : { environment: action.environment };
    const result = await settle(
      client.POST("/api/v1/applications/plan", { ...options, params: { header, query } }),
    );
    if (!result.ok) throw failure(result.failure);
    const plan = envelope(result.data);
    if (
      plan?.generation !== header["X-Expected-Generation"] ||
      (base !== undefined && base.id !== plan.application_id)
    )
      throw new Error("The plan does not match this revision.");
    return {
      fields: plan.changes,
      environments: plan.environments ?? [],
      issues: plan.plan.diagnostics,
      coverage: plan.runtime_coverage,
      rollouts: plan.rollouts,
      baseline:
        base === undefined
          ? "New application"
          : plan.operation !== undefined && plan.operation !== null
            ? `Last deployment • Revision ${String(plan.operation.generation)}`
            : plan.runtime_coverage === "omitted"
              ? "Saved manifest"
              : "No previous deployment",
    } satisfies Review;
  }
  const remove = action.remove ?? [];
  if (remove.length > 0 && (base === undefined || !permitted(current, base.id, "apps:delete")))
    throw new Error("You need apps:delete to remove these environments.");
  const result = await settle(
    client.POST("/api/v1/applications/apply", {
      ...options,
      params: {
        header: { ...header, "Idempotency-Key": action.key },
        query: {
          deploy: false,
          ...(remove.length === 0 ? {} : { delete_environments: remove.join(",") }),
        },
      },
    }),
  );
  if (!result.ok) throw failure(result.failure);
  const saved = envelope(result.data);
  if (
    typeof saved?.application_id !== "string" ||
    (base !== undefined && base.id !== saved.application_id) ||
    typeof saved.generation !== "number"
  )
    throw new Error("Save unconfirmed. Check the application before trying again.");
  return saved;
}

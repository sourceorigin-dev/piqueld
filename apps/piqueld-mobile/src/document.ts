import { settle, type Client, type Schemas } from "@piqueld/client";
import { permitted } from "./commands.ts";
import { envelope, failure, type Installation } from "./session.ts";

export type Revision = Pick<Schemas["ApplicationSummary"], "id" | "generation" | "name">;
export interface Document {
  base?: Revision;
  text: string;
}
export interface Review {
  fields: string[];
  environments: string[];
  issues: string[];
}

export async function manifest(
  client: Client,
  current: Installation,
  draft: Document,
  signal: AbortSignal,
  key?: string,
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
  if (key === undefined) {
    const result = await settle(
      client.POST("/api/v1/applications/plan", { ...options, params: { header } }),
    );
    if (!result.ok) throw failure(result.failure);
    const plan = envelope(result.data);
    if (
      plan?.generation !== header["X-Expected-Generation"] ||
      (base !== undefined && base.id !== plan.application_id)
    )
      throw new Error("The plan does not match this revision.");
    return {
      fields: plan.changes.map((c) => c.field),
      environments: (plan.environments ?? []).map((c) => `${c.environment} • ${c.change}`),
      issues: plan.plan.diagnostics.map((d) => d.message),
    };
  }
  const result = await settle(
    client.POST("/api/v1/applications/apply", {
      ...options,
      params: { header: { ...header, "Idempotency-Key": key }, query: { deploy: false } },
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

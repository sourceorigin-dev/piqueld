import { settle, type Client, type Schemas } from "@piqueld/client";

import { permitted } from "./commands.ts";
import { failure, envelope, type Installation } from "./session.ts";

export async function settings(client: Client, signal: AbortSignal) {
  const result = await settle(client.GET("/api/v1/system/settings", { signal }));
  if (!result.ok) throw failure(result.failure);
  const items = result.data.data;
  if (!Array.isArray(items)) throw new Error("Missing daemon settings.");
  return items.filter((item) => !/^(notifications?|relay)\./.test(item.key));
}

export function matches(setting: Schemas["Setting"], latest: Schemas["Setting"] | undefined) {
  return (
    latest !== undefined &&
    latest.value === setting.value &&
    latest.source === setting.source &&
    latest.default === setting.default &&
    latest.editable === setting.editable
  );
}

export async function saveSetting(
  client: Client,
  current: Installation,
  setting: Schemas["Setting"],
  value: string | boolean | number | null | undefined,
  signal: AbortSignal,
) {
  if (!permitted(current, undefined, "settings:manage"))
    throw new Error("You need settings:manage.");
  const latest = (await settings(client, signal)).find((row) => row.key === setting.key);
  if (!matches(setting, latest))
    throw new Error("The setting changed. Go back and reopen it to review the saved value.");
  const params = { path: { key: setting.key } };
  const result = await settle(
    value === undefined
      ? client.DELETE("/api/v1/system/settings/{key}", { params, signal })
      : client.PUT("/api/v1/system/settings/{key}", { params, signal, body: { value } }),
  );
  if (!result.ok) throw failure(result.failure);
  const saved = envelope(result.data);
  if (saved?.key !== setting.key) throw new Error("Refresh to check the saved value.");
  return saved;
}

/** Grants in one order, to tell whether two lists allow the same. */
export function canonical(grants: Schemas["Grants"]) {
  return JSON.stringify(
    grants
      .flatMap(({ permission, applications }) =>
        (applications ?? ["*"]).map((id) => `${permission} ${id}`),
      )
      .sort(),
  );
}

export interface Recipient {
  kind: "account" | "agent";
  id: string;
  label: string;
  grants: Schemas["Grants"];
}

export async function saveGrants(
  client: Client,
  { id, kind, label, grants: before }: Recipient,
  grants: Schemas["Grants"],
  signal: AbortSignal,
) {
  const agent = kind === "agent";
  const result = await settle(client.GET("/api/v1/auth/directory", { signal }));
  if (!result.ok) throw failure(result.failure);
  const current = agent
    ? result.data.credentials.find((row) => row.id === id && row.kind === "agent")
    : result.data.users.find((row) => row.user.id === id);
  if (
    current === undefined ||
    canonical(current.grants ?? []) !== canonical(before) ||
    ("user" in current ? current.user.username : current.name) !== label
  )
    throw new Error("Someone else changed this access. Close the form and review it again.");
  const body: Schemas["Manage"] = agent
    ? { action: "set_agent_grants", id, grants }
    : { action: "set_grants", user_id: id, grants };
  const saved = await settle(client.POST("/api/v1/auth/manage", { body, signal }));
  if (!saved.ok) throw failure(saved.failure, body.action);
}

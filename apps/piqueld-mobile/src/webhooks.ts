import { settle, type Client, type Failure, type Result, type Schemas } from "@piqueld/client";

import { permitted } from "./commands.ts";
import { envelope, failure, responseObject, type Installation } from "./session.ts";

export type Delivery = Schemas["NotificationDelivery"];
export type Destination = Schemas["NotificationDestination"];

export const categories: Record<Schemas["NotificationCategory"], string> = {
  build_failures: "Build failures",
  deployment_failures: "Deployment failures",
  service_degradation: "Service degradation",
  daemon_failures: "Daemon failures",
  recovery: "Recoveries",
  security: "Security events",
  daemon_started: "Daemon starts",
  daemon_rolled_back: "Roll-backs",
  deployment_succeeded: "Deployments",
  update_available: "Updates",
  update_succeeded: "Installed updates",
  update_failed: "Failed updates",
};

export const kinds = { discord: "Discord", slack: "Slack", json: "JSON" } as const;

export function webhookAccess(profile: Installation, sample = false) {
  const history = sample || permitted(profile, undefined, "system:read");
  const manage = sample || permitted(profile, undefined, "notifications:manage");
  return {
    list: history || manage,
    manage,
    history,
    retry: history && (sample || permitted(profile, undefined, "system:operate")),
  };
}

/** A category keeps its draft message even while switched off. */
export function destinationDraft(settings?: Schemas["DestinationSettings"]) {
  const selected = settings?.applications ?? "all";
  return {
    kind: settings?.kind ?? "discord",
    enabled: settings?.enabled ?? true,
    previews: settings?.previews ?? false,
    all: selected === "all",
    applications: selected === "all" ? [] : selected.only,
    rules: Object.entries(categories).map(([category, label]) => ({
      category,
      label,
      checked:
        settings === undefined
          ? category !== "deployment_succeeded"
          : category in settings.categories,
      message: settings?.categories[category]?.message ?? "",
    })),
  };
}

export function destinationRequest(
  draft: ReturnType<typeof destinationDraft>,
  url: string,
): Schemas["DestinationRequest"] {
  const { kind, enabled, previews, all, applications, rules } = draft;
  const selected: Schemas["DestinationSettings"]["categories"] = {};
  for (const rule of rules) {
    if (!rule.checked) continue;
    const message = rule.message.trim();
    if (Array.from(message).length > 1000) {
      if (kind !== "slack")
        throw new Error(`${rule.label} messages can have up to 1,000 characters.`);
      selected[rule.category] = { message: null };
    } else selected[rule.category] = { message: message === "" ? null : message };
  }
  return {
    settings: {
      kind,
      enabled,
      previews,
      applications: all ? "all" : { only: applications },
      categories: selected,
    },
    ...(url.trim() === "" ? {} : { url: url.trim() }),
  };
}

/** Keep URLs out of error notices, including replies from a proxy. */
function summary(text: string) {
  return text.replace(/https?:\/\/\S+/gi, "[redacted]");
}

function refused(error: Failure) {
  const reason = failure(error);
  reason.message = summary(reason.message);
  return reason;
}

export async function destinations(client: Client, signal: AbortSignal) {
  const result = await settle(client.GET("/api/v1/notifications/destinations", { signal }));
  if (!result.ok) throw refused(result.failure);
  const items = responseObject(result.data)?.data;
  if (!Array.isArray(items)) throw new Error("Missing webhook destinations.");
  return items.map((item): Destination => ({
    name: item.name,
    settings: item.settings,
    configured: item.configured === true,
    overrides_stored: item.overrides_stored === true,
    created_at_ms: item.created_at_ms,
    updated_at_ms: item.updated_at_ms,
  }));
}

export async function deliveries(client: Client, signal: AbortSignal, cursor?: string) {
  const result = await settle(
    client.GET("/api/v1/notifications/deliveries", {
      signal,
      params: { query: cursor === undefined ? {} : { cursor } },
    }),
  );
  if (!result.ok) throw refused(result.failure);
  const page = envelope(result.data);
  if (!Array.isArray(page?.items)) throw new Error("Missing webhook deliveries.");
  return {
    items: page.items.map((item) => ({ ...item, last_error: summary(item.last_error ?? "") })),
    next: page.next_cursor,
  };
}

type Action =
  | {
      type: "save";
      name: string;
      body: Schemas["DestinationRequest"];
      previous: Destination | undefined;
    }
  | { type: "test" | "delete"; destination: Destination }
  | { type: "retry"; delivery: Delivery };

/** A lost acknowledgement must never cause another send. */
function confirmed<T>(
  result: Result<{ data: T }>,
  advice: string,
  accepted: (value: T) => boolean,
) {
  const value = result.ok ? responseObject(result.data)?.data : undefined;
  if (value !== undefined && accepted(value)) return value;
  if (
    !result.ok &&
    (result.failure.kind === "denied" ||
      (result.failure.kind === "api" && result.failure.status < 500))
  )
    throw refused(result.failure);
  throw new Error(`No confirmation from piqueld. ${advice} before trying again.`);
}

function acknowledged(value: unknown) {
  return value === true;
}

export async function changeWebhook(
  client: Client,
  current: Installation,
  action: Action,
  signal: AbortSignal,
) {
  const access = webhookAccess(current);
  if (action.type === "retry") {
    if (!access.retry)
      throw new Error("You need system:read and system:operate to retry a delivery.");
    if (action.delivery.state !== "failed")
      throw new Error("Only failed deliveries can be retried.");
    const result = await settle(
      client.POST("/api/v1/notifications/deliveries/{id}/retry", {
        params: { path: { id: action.delivery.id } },
        signal,
      }),
    );
    confirmed(result, "Check delivery history", acknowledged);
    return;
  }
  if (!access.manage)
    throw new Error("You need notifications:manage to change or test destinations.");
  const previous = action.type === "save" ? action.previous : action.destination;
  const name = action.type === "save" ? action.name : action.destination.name;
  const saved = (await destinations(client, signal)).find((item) => item.name === name);
  if (saved?.configured === true) throw new Error("The configuration file sets this destination.");
  if (saved?.updated_at_ms !== previous?.updated_at_ms || saved?.name !== previous?.name)
    throw new Error("The destination changed. Reopen it to check its settings.");
  const params = { path: { name } };
  switch (action.type) {
    case "save": {
      const result = await settle(
        client.PUT("/api/v1/notifications/destinations/{name}", {
          params,
          signal,
          body: action.body,
        }),
      );
      confirmed(result, "Check the destination", (item) => responseObject(item)?.name === name);
      break;
    }
    case "delete": {
      const result = await settle(
        client.DELETE("/api/v1/notifications/destinations/{name}", { params, signal }),
      );
      confirmed(result, "Check the destination list", acknowledged);
      break;
    }
    case "test": {
      const result = await settle(
        client.POST("/api/v1/notifications/destinations/{name}/test", { params, signal }),
      );
      const test = confirmed(
        result,
        "Check the receiver",
        (item) => typeof responseObject(item)?.delivered === "boolean",
      );
      if (!test.delivered)
        throw new Error(summary(test.error ?? "The receiver didn’t acknowledge the test."));
      break;
    }
  }
}

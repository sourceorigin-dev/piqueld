import { settle, type Client, type Schemas } from "@piqueld/client";

import { permitted } from "./commands.ts";
import type { ViewProfile } from "./profileScreen.tsx";
import type { Simulation } from "./simulation.ts";
import { envelope, failure } from "./session.ts";

/** Which events to show, from the whole installation down to one attempt. */
export interface EventScope {
  application?: string | undefined;
  environment?: Schemas["EnvironmentSummary"] | undefined;
  operation?: string | undefined;
  attempt?: number | undefined;
}

export const filters = ["Everything", "Failures", "Daemon"] as const;

export function canReadEvents(profile: ViewProfile, application: string) {
  return profile.origin === undefined || permitted(profile, application, "events:read");
}

export function failed(event: Schemas["Event"]) {
  return typeof event.error_code === "string" || typeof event.diagnostic?.id === "string";
}

/** The same scope identifies the cached list and every page requested from the daemon. */
export function eventHistory(
  { application, environment, operation, attempt }: EventScope,
  filter: (typeof filters)[number],
) {
  const query = {
    descending: true,
    limit: 50,
    errors_only: filter === "Failures",
    ...(application === undefined ? {} : { application_id: application }),
    ...(environment === undefined ? {} : { environment_id: environment.id }),
    ...(operation === undefined ? {} : { operation_id: operation }),
    ...(attempt === undefined ? {} : { attempt }),
    ...(filter === "Daemon" ? { scope: "daemon" as const } : {}),
  };
  const within = (event: Schemas["Event"]) =>
    (application === undefined || event.application_id === application) &&
    (environment === undefined || event.environment_id === environment.id) &&
    (operation === undefined || event.operation_id === operation) &&
    (attempt === undefined || event.attempt === attempt);
  return {
    resource: "events/" + JSON.stringify(query),
    interval: 10_000,
    sample: (simulation: Simulation) =>
      simulation.events.filter(
        (event) =>
          within(event) &&
          (!query.errors_only || failed(event)) &&
          (query.scope === undefined || event.scope === query.scope),
      ),
    load: async (client: Client, signal: AbortSignal, cursor?: string) => {
      const result = await settle(
        client.GET("/api/v1/events", {
          signal,
          params: { query: cursor === undefined ? query : { ...query, cursor } },
        }),
      );
      if (!result.ok) throw failure(result.failure);
      const data = envelope(result.data);
      if (!Array.isArray(data?.items) || data.items.some((item) => !within(item)))
        throw new Error("The dashboard returned unexpected events.");
      return { items: data.items, next: data.next_cursor };
    },
  };
}

type Applications = Pick<ViewProfile, "applications">;

/** An application and environment by name, as far as this account can see them. */
export function subject(
  profile: Applications,
  application: string | null | undefined,
  environment: string | null | undefined,
) {
  const app = profile.applications.find(
    (item) => item.id === application || item.environments.some((env) => env.id === environment),
  );
  const env = app?.environments.find((item) => item.id === environment);
  const names = [app?.name ?? application, env?.name ?? environment].filter(Boolean);
  return names.length === 0 ? "Application" : names.join(" / ");
}

export function describe(profile: Applications, event: Schemas["Event"]) {
  const { scope, kind, diagnostic, message, resource, error_code, application_id, environment_id } =
    event;
  return {
    subject: scope === "daemon" ? "Daemon" : subject(profile, application_id, environment_id),
    title: kind.charAt(0).toUpperCase() + kind.slice(1).replaceAll("_", " "),
    detail: [
      diagnostic?.summary ?? message,
      resource,
      diagnostic === undefined || diagnostic === null ? error_code : null,
    ]
      .filter(Boolean)
      .join("\n"),
  };
}

/** Match the text shown in an event row against a lower-case search term. */
export function matchesEvent(profile: Applications, event: Schemas["Event"], term: string) {
  return Object.values(describe(profile, event)).some((text) => text.toLowerCase().includes(term));
}

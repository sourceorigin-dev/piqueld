/** A built-in installation with made-up data and no session. */
import type { Schemas } from "@piqueld/client";

import type { Installation } from "./session.ts";

const now = Date.now();
const minutes = (count: number): number => now - count * 60_000;

/** An application of the sample installation, with an environment of each name and state. */
function application(
  name: string,
  environments: [string, Schemas["ApplicationState"]][],
): Schemas["ApplicationSummary"] {
  const id = `app-${name}`;
  return {
    id,
    name,
    generation: 4,
    delete_intent: false,
    created_at_ms: minutes(60 * 24 * 30),
    updated_at_ms: minutes(12),
    environments: environments.map(([environment, state]) => ({
      id: `${id}-${environment}`,
      application_id: id,
      name: environment,
      source: { type: "saved" },
      delete_intent: false,
      created_at_ms: minutes(60 * 24 * 30),
      updated_at_ms: minutes(12),
      status: { environment_id: `${id}-${environment}`, state, updated_at_ms: minutes(2) },
    })),
  };
}

const applications = [
  application("billing", [
    ["production", "degraded"],
    ["staging", "ready"],
  ]),
  application("docs", [["production", "ready"]]),
  application("internal-tools", []),
  application("search", [["production", "failed"]]),
  application("storefront", [
    ["production", "ready"],
    ["staging", "deploying"],
  ]),
];

export const sample = {
  id: "sample",
  name: "Sample installation",

  applications,
  overview: {
    as_of_ms: minutes(1),
    fresh_since_ms: minutes(10),
    applications: applications.length,
    environments: 6,
    previews: 1,
    healthy_replicas: 17,
    desired_replicas: 19,
    missing_observations: 0,
    stale_observations: 0,
    newest_observation_ms: minutes(1),
    oldest_observation_ms: minutes(4),
    problem_count: 2,
    problems: [
      {
        kind: "deployment_failed",
        application: "search",
        application_id: "app-search",
        environment: "production",
        environment_id: "app-search-production",
        preview: false,
        reason: "The indexer service exited with status 1 before passing its health check.",
        observed_at_ms: minutes(8),
        attempt: 2,
      },
      {
        kind: "unhealthy",
        application: "billing",
        application_id: "app-billing",
        environment: "production",
        environment_id: "app-billing-production",
        preview: false,
        reason: "1 of 3 api replicas is failing its health check.",
        observed_at_ms: minutes(3),
      },
    ],
    active_count: 1,
    active: [
      {
        kind: "apply",
        state: "running",
        application: "storefront",
        application_id: "app-storefront",
        environment: "staging",
        environment_id: "app-storefront-staging",
        operation_id: "op-storefront-staging-5",
        preview: false,
        attempt: 1,
        target_generation: 5,
        current_generation: 4,
        updated_at_ms: minutes(1),
      },
    ],
  },
} satisfies Installation & { id: string; name: string; overview: Schemas["Overview"] };

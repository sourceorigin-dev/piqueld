/**
 * The installations the app can show: a built-in sample installation of
 * made-up data, and the daemons signed in to since the app started. Signed-in
 * profiles live only in memory until the app closes.
 */

import type { Client, Schemas } from "@piqueld/client";
import { useLocalSearchParams } from "expo-router";
import { useSyncExternalStore } from "react";

/** A signed-in daemon's session. */
export interface Session {
  /** The account the session signs in. */
  account: Schemas["User"];
  /** Reads the daemon with the session's token. */
  client: Client;
}

/** An installation the app shows, and what it last read from it. */
export interface Profile {
  /** Identifies the profile in the app's routes: the dashboard's host and port. */
  id: string;
  /** What the profile is called. */
  name: string;
  /** The daemon's dashboard origin. */
  origin: string;
  /** The session it was read with; `undefined` for the sample, whose data is made up. */
  session: Session | undefined;
  /** Unavailable when the account lacks application read access. */
  overview: Schemas["Overview"] | undefined;
  applications: Schemas["ApplicationSummary"][];
}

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

const sample: Profile = {
  id: "sample",
  name: "Sample installation",
  origin: "https://piqueld.example",
  session: undefined,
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
};

/** The profiles, in the order the app lists them: the sample first. */
class Profiles {
  #list: readonly Profile[] = [sample];
  readonly #listeners = new Set<() => void>();

  /** Every profile. */
  list = (): readonly Profile[] => this.#list;

  /** Calls `listener` whenever the list changes; returns what stops it. */
  subscribe = (listener: () => void): (() => void) => {
    this.#listeners.add(listener);
    return () => {
      this.#listeners.delete(listener);
    };
  };

  /** Adds `profile`, in place of any with its ID. */
  add(profile: Profile): void {
    const others = this.#list.filter(({ id }) => id !== profile.id);
    this.#list = [...others, profile];
    for (const listener of this.#listeners) listener();
  }
}

/** The app's profiles. */
export const profiles = new Profiles();

/** Every profile; re-renders when one is added. */
export function useProfiles(): readonly Profile[] {
  return useSyncExternalStore(profiles.subscribe, profiles.list);
}

/** The profile the current route's `[profile]` segment names, or `undefined` if there is none. */
export function useRouteProfile(): Profile | undefined {
  const { profile } = useLocalSearchParams<{ profile: string }>();
  return useProfiles().find(({ id }) => id === profile);
}

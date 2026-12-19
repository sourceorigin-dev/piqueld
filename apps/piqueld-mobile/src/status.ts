/**
 * The words and tones the app shows for the API's states. Each table names
 * every value of its union, so a state the API adds fails to compile until
 * it has words here.
 */

import type { Schemas } from "@piqueld/client";

import type { Tone } from "./theme.ts";

/** A state as the app shows it: a word, and the tone to show it in. */
export interface Status {
  label: string;
  tone: Tone;
}

/** How each environment state reads. */
export const environmentStatus: Record<Schemas["ApplicationState"], Status> = {
  not_deployed: { label: "Not deployed", tone: "muted" },
  pending: { label: "Pending", tone: "pending" },
  deploying: { label: "Deploying", tone: "pending" },
  ready: { label: "Running", tone: "ok" },
  degraded: { label: "Degraded", tone: "warn" },
  deleting: { label: "Deleting", tone: "pending" },
  failed: { label: "Failed", tone: "bad" },
};

/** What each kind of problem means, in a few words. */
export const problemStatus: Record<Schemas["ProblemKind"], Status> = {
  deployment_failed: { label: "Deployment failed", tone: "bad" },
  environment_failed: { label: "Environment failed", tone: "bad" },
  unhealthy: { label: "Unhealthy", tone: "warn" },
  stale: { label: "No recent health check", tone: "warn" },
  long_running: { label: "Taking long", tone: "warn" },
};

/** What each kind of operation does, as a verb in progress. */
export const operationLabel: Record<Schemas["OperationKind"], string> = {
  apply: "Deploying",
  refresh: "Refreshing",
  delete: "Deleting",
};

/** The state of an environment the daemon has no status for yet. */
export const noStatus = environmentStatus.not_deployed;

/** Whether an environment in `state` needs someone to look at it. */
export function needsAttention(state: Schemas["ApplicationState"]): boolean {
  const { tone } = environmentStatus[state];
  return tone === "bad" || tone === "warn";
}

/** The words and tones the app shows for the API's states. */

import type { Schemas } from "@piqueld/client";

import type { Tone } from "./theme.ts";

/** A state as the app shows it: a word, and the tone to show it in. */
export interface Status {
  label: string;
  tone: Tone;
}

export const checkStatus = {
  ready: { value: "Ready", tone: "ok" },
  pending: { value: "Pending", tone: "pending" },
  degraded: { value: "Degraded", tone: "warn" },
  blocked: { value: "Blocked", tone: "bad" },
  unconfigured: { value: "Not set up", tone: "muted" },
  disabled: { value: "Off", tone: "muted" },
} as const;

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
  refresh: "Deploying",
  delete: "Deleting",
};

/** Whether the displayed status needs someone to look at it. */
export function needsAttention({ tone }: Status): boolean {
  return tone === "bad" || tone === "warn";
}

export const deliveryStatus: Record<Schemas["DeliveryState"], Status> = {
  pending: { label: "Pending", tone: "pending" },
  delivered: { label: "Delivered", tone: "ok" },
  failed: { label: "Failed", tone: "bad" },
  cancelled: { label: "Cancelled", tone: "muted" },
};

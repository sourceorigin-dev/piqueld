import type { Schemas } from "@piqueld/client";

import { environmentStatus, type Status } from "./status.ts";

function statusFor<T extends string>(labels: Record<T, Status>, state: T): Status {
  return Object.hasOwn(labels, state) ? labels[state] : { label: state, tone: "muted" };
}

export function running(environment: Schemas["EnvironmentSummary"]): Status {
  if (environment.delete_intent) return environmentStatus.deleting;
  if (environment.run_state === "stopped") return { label: "Stopped", tone: "muted" };
  return statusFor(environmentStatus, environment.status?.state ?? "not_deployed");
}

type State = Schemas["OperationState"] | Schemas["StepState"];
const outcomes: Record<State, Status> = {
  requested: { label: "Queued", tone: "pending" },
  running: { label: "In progress", tone: "pending" },
  succeeded: { label: "Succeeded", tone: "ok" },
  failed: { label: "Failed", tone: "bad" },
  cancelled: { label: "Cancelled", tone: "muted" },
  superseded: { label: "Superseded", tone: "muted" },
  forecast: { label: "Expected", tone: "muted" },
  planned: { label: "Planned", tone: "muted" },
  retrying: { label: "Retrying", tone: "warn" },
  interrupted: { label: "Interrupted", tone: "warn" },
};

export function outcome(state: State): Status {
  return statusFor(outcomes, state);
}

const phases: Partial<Record<Schemas["Phase"], string>> = {
  preparing: "Prepare deployment",
  fetching_manifest: "Fetch manifest",
  building_git: "Build from Git",
  resolving_image: "Resolve image",
  planning: "Plan changes",
  ensure_network: "Set up network",
  ensure_volume: "Set up volume",
  ensure_service: "Update service",
  wait_for_service: "Wait for healthy replicas",
  routing: "Configure routes",
  observation: "Check runtime",
};

export function optionalText(value: unknown): string | null {
  const text = typeof value === "string" ? value.trim() : "";
  return text === "" ? null : text;
}

export function stepName(phase: Schemas["Phase"]): string {
  const label = Object.hasOwn(phases, phase) ? phases[phase] : undefined;
  return label ?? phase.charAt(0).toUpperCase() + phase.slice(1).replaceAll("_", " ");
}

/** The step a deployment failed in, and everything the daemon said about it. */
export function failureDetail({ phase, error_message, error_code }: Schemas["Operation"]) {
  return {
    title: typeof phase === "string" ? stepName(phase) : "Deployment",
    detail: optionalText(error_message) ?? optionalText(error_code) ?? "No details were recorded.",
  };
}

/** The same in a line, for a list. */
export function failureSummary(operation: Schemas["Operation"]): string {
  const { phase, error_message, error_code } = operation;
  const firstLine = optionalText(error_message)?.split(/[\r\n]/, 1)[0];
  const summary = firstLine ?? optionalText(error_code) ?? "No failure details recorded.";
  const message = summary.length > 240 ? `${summary.slice(0, 239)}…` : summary;
  return typeof phase === "string" && phase.trim() !== ""
    ? `${stepName(phase)}. ${message}`
    : message;
}

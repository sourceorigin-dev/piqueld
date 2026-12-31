import type { Schemas } from "@piqueld/client";

import { environmentStatus, type Status } from "./status.ts";

export function running(environment: Schemas["EnvironmentSummary"]): Status {
  if (environment.delete_intent) return environmentStatus.deleting;
  if (environment.run_state === "stopped") return { label: "Stopped", tone: "muted" };
  return environmentStatus[environment.status?.state ?? "not_deployed"];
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
  return Object.hasOwn(outcomes, state) ? outcomes[state] : { label: state, tone: "muted" };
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

export function stepName(phase: Schemas["Phase"]): string {
  return phases[phase] ?? phase.charAt(0).toUpperCase() + phase.slice(1).replaceAll("_", " ");
}

export function failureSummary(operation: Schemas["Operation"]): string {
  const { phase, error_message, error_code } = operation;
  const firstLine = error_message?.trim().split(/\r?\n/, 1)[0] ?? "";
  const summary = firstLine === "" ? (error_code ?? "No failure details recorded.") : firstLine;
  const message = summary.length > 240 ? `${summary.slice(0, 239)}…` : summary;
  return phase === undefined || phase === null ? message : `${stepName(phase)}. ${message}`;
}

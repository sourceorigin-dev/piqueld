import { settle, type Client, type Schemas } from "@piqueld/client";

import { validDeploymentId } from "./deployments.ts";
import { envelope, failure, type Installation } from "./session.ts";

export interface Target {
  application: Schemas["ApplicationSummary"];
  environment: Schemas["EnvironmentSummary"];
}

export type Action = "Start" | "Stop";

export function canDeploy({ grants }: Installation, application: string) {
  return (
    grants?.some(
      (grant) =>
        grant.permission === "admin" ||
        (grant.permission === "apps:deploy" &&
          (grant.applications === null ||
            grant.applications === undefined ||
            grant.applications.includes(application))),
    ) === true
  );
}

export async function submit(
  client: Client,
  current: Installation,
  { application, environment }: Target,
  action: Action,
  key: string,
  signal: AbortSignal,
) {
  const app = current.applications.find((item) => item.id === application.id);
  const target = app?.environments.find((item) => item.id === environment.id);
  if (!canDeploy(current, application.id))
    throw new Error("You need apps:deploy access to this application.");
  if (
    app === undefined ||
    target?.application_id !== app.id ||
    app.name !== application.name ||
    target.name !== environment.name ||
    app.generation !== application.generation ||
    app.delete_intent ||
    target.delete_intent ||
    target.kind?.type === "preview" ||
    target.run_state !== environment.run_state ||
    target.latest_operation?.id !== environment.latest_operation?.id
  )
    throw new Error("The environment changed. Check its current state before continuing.");
  const params = {
    path: { id: target.id },
    query: { expected_generation: app.generation },
    header: { "Idempotency-Key": key },
  };
  const response = await settle(
    action === "Stop"
      ? client.POST("/api/v1/environments/{id}/stop", { params, signal })
      : client.POST("/api/v1/environments/{id}/start", { params, signal }),
  );
  if (
    !response.ok &&
    (response.failure.kind === "denied" ||
      (response.failure.kind === "api" && response.failure.status < 500))
  )
    throw failure(response.failure);
  const result = response.ok ? envelope(response.data) : undefined;
  if (result?.environment_id !== target.id || !validDeploymentId(result.operation_id)) {
    throw new Error(
      "No confirmation from the daemon. The change may have started. Check the environment before trying again.",
    );
  }
  return result;
}

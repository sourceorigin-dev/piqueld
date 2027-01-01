import { settle, type Client, type paths, type Schemas } from "@piqueld/client";

import { validDeploymentId } from "./deployments.ts";
import { envelope, failure, type Installation } from "./session.ts";

export interface Target {
  application: Schemas["ApplicationSummary"];
  environment: Schemas["EnvironmentSummary"];
}

export interface Promotion {
  promote: "release" | { deployment: string };
  release: string;
  source: string;
}

export type Action = Promotion | "Start" | "Stop" | "Deploy" | "Retry" | { restore: string };

export function permitted(
  { grants }: Installation,
  application: string | undefined,
  permission: Schemas["Permission"],
) {
  return (
    grants?.some(
      (grant) =>
        (grant.permission === "admin" ||
          grant.permission === permission ||
          (permission === "previews:deploy" && grant.permission === "apps:deploy") ||
          (permission === "previews:delete" && grant.permission === "apps:delete")) &&
        (grant.applications === null ||
          grant.applications === undefined ||
          (application !== undefined && grant.applications.includes(application))),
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
  if (!permitted(current, application.id, "apps:deploy"))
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
  const path = { id: target.id };
  const header = { "Idempotency-Key": key };
  const params = { path, query: { expected_generation: app.generation }, header };
  const request = () => {
    if (typeof action === "object" && "promote" in action) {
      if (
        target.source.type !== "promoted" ||
        target.source.environment !== action.source ||
        !validDeploymentId(action.release) ||
        (action.promote !== "release" && !validDeploymentId(action.promote.deployment))
      )
        throw new Error("The promotion source changed. Check the plan again.");
      return client.POST("/api/v1/environments/{id}/promote", {
        params: { path, header },
        body: {
          ...(action.promote === "release"
            ? { release: action.release }
            : { deployment: action.promote.deployment }),
          expected_generation: app.generation,
        },
        signal,
      });
    }
    if (typeof action === "object")
      return client.POST("/api/v1/environments/{id}/restore", {
        params: { path, header },
        body: { deployment: action.restore },
        signal,
      });
    switch (action) {
      case "Start":
        return client.POST("/api/v1/environments/{id}/start", { params, signal });
      case "Stop":
        return client.POST("/api/v1/environments/{id}/stop", { params, signal });
      case "Retry":
        return client.POST("/api/v1/environments/{id}/reconcile", { params, signal });
      case "Deploy":
        return client.POST("/api/v1/environments/{id}/deploy", { params, signal });
    }
  };
  if (
    action === "Retry" &&
    (target.latest_operation?.state !== "failed" ||
      target.latest_operation.attempt !== environment.latest_operation?.attempt)
  )
    throw new Error("The latest attempt changed. Check deployment history.");
  const response = await settle(request());
  if (
    !response.ok &&
    (response.failure.kind === "denied" ||
      (response.failure.kind === "api" && response.failure.status < 500))
  )
    throw failure(response.failure);
  const result = response.ok ? envelope(response.data) : undefined;
  if (
    result?.environment_id !== target.id ||
    !validDeploymentId(result.operation_id) ||
    (typeof action === "object" &&
      "promote" in action &&
      (!("release_id" in result) || result.release_id !== action.release))
  ) {
    throw new Error(
      "No confirmation from the daemon. The change may have started. Check the environment before trying again.",
    );
  }
  return result;
}

/** Create an empty application named `name`, and return its ID. */
export async function createApplication(
  client: Client,
  current: Installation,
  name: string,
  key: string,
  signal: AbortSignal,
) {
  if (!permitted(current, undefined, "apps:create"))
    throw new Error("You need apps:create to add an application.");
  const result = await settle(
    client.POST("/api/v1/applications", {
      params: { query: { deploy: false }, header: { "Idempotency-Key": key } },
      body: { value: name },
      signal,
    }),
  );
  if (!result.ok) throw failure(result.failure);
  const saved = envelope(result.data);
  if (typeof saved?.application_id !== "string")
    throw new Error(
      "No confirmation from the daemon. Check your applications before trying again.",
    );
  return saved.application_id;
}

type Put<P> = P extends keyof paths
  ? paths[P] extends { put: { requestBody: { content: { "application/json": infer Body } } } }
    ? Body
    : never
  : never;
type Application = "/api/v1/applications/{id}";
type ServiceParts = {
  [P in keyof paths]: P extends `${Application}/services/{service}/${infer Part}`
    ? Part extends `${string}/${string}`
      ? never
      : Put<P> extends never
        ? never
        : Part
    : never;
}[keyof paths];
type Parts =
  "variables" | "volumes" | "routes" | "jobs" | "exports" | "imports" | "generated-secrets";

/** The part of one service and the body its PUT endpoint accepts. */
export type ServiceSetting = {
  [P in ServiceParts]: { part: P; body: Put<`${Application}/services/{service}/${P}`> };
}[ServiceParts];

/** One edit of the saved configuration: a part to replace, or a service to add or remove. */
export type Configuration =
  | { add: Schemas["Service"] }
  | { remove: string }
  | { [P in Parts]: { part: P; body: Put<`${Application}/${P}`>; service?: never } }[Parts]
  | ({ service: string } & ServiceSetting);

/** Save one edit of an application’s configuration without deploying it. Returns its revision. */
export async function configure(
  client: Client,
  current: Installation,
  application: Target["application"],
  edit: Configuration,
  key: string,
  signal: AbortSignal,
) {
  const app = current.applications.find((item) => item.id === application.id);
  if (!permitted(current, application.id, "apps:write"))
    throw new Error("You need apps:write access to this application.");
  if (
    app === undefined ||
    app.delete_intent ||
    app.name !== application.name ||
    app.generation !== application.generation
  )
    throw new Error("The application changed. Refresh the manifest and check the new revision.");
  const service = "remove" in edit ? edit.remove : "service" in edit ? edit.service : "";
  const options = {
    params: {
      path: { id: app.id, service },
      query: { expected_generation: app.generation, deploy: false },
      header: { "Idempotency-Key": key },
    },
    signal,
  };
  const request = () => {
    if ("add" in edit)
      return client.POST("/api/v1/applications/{id}/services", { ...options, body: edit.add });
    if ("remove" in edit)
      return client.DELETE("/api/v1/applications/{id}/services/{service}", options);
    if (edit.service === undefined)
      return client.PUT(`/api/v1/applications/{id}/${edit.part}`, { ...options, body: edit.body });
    return client.PUT(`/api/v1/applications/{id}/services/{service}/${edit.part}`, {
      ...options,
      body: edit.body,
    });
  };
  const response = await settle(request());
  if (!response.ok) throw failure(response.failure);
  const data = envelope(response.data);
  if (data?.application_id !== app.id || typeof data.generation !== "number")
    throw new Error("No save confirmation. Check the manifest before trying again.");
  return data.generation;
}

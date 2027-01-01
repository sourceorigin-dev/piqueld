import { settle, type Client, type Schemas } from "@piqueld/client";

import { permitted, type Target } from "./commands.ts";
import { failure, type Installation } from "./session.ts";

type Environment = Target["environment"];
export type Edit =
  | { kind: "create"; input: Schemas["CreateEnvironmentRequest"] }
  | { kind: "repository"; value: Schemas["RepositoryManifest"] | null; wasSyncing: boolean }
  | { kind: "name"; value: string }
  | { kind: "remove" }
  | ({ env: Environment } & (
      | { kind: "visibility"; value: Schemas["Visibility"] }
      | { kind: "rollback"; value: Schemas["Rollback"] | null }
      | { kind: "rename"; name: string }
      | { kind: "delete" }
      | { kind: "sync" | "telemetry"; enabled: boolean }
      | { kind: "branch"; branch: string; commit?: string }
      | { kind: "source"; source?: string }
    ));

function permission(edit: Edit) {
  switch (edit.kind) {
    case "remove":
    case "delete":
      return "apps:delete";
    case "telemetry":
      return "telemetry:grant";
    case "rename":
    case "name":
    case "repository":
    case "visibility":
    case "rollback":
    case "sync":
    case "source":
    case "branch":
    case "create":
      return "apps:write";
  }
}

export async function modify(
  client: Client,
  current: Installation,
  app: Target["application"],
  edit: Edit,
  key: string,
  signal: AbortSignal,
) {
  const fresh = current.applications.find((row) => row.id === app.id);
  const scope = permission(edit);
  if (!permitted(current, scope === "telemetry:grant" ? undefined : app.id, scope))
    throw new Error(`You need ${scope}.`);
  if (
    fresh === undefined ||
    fresh.delete_intent ||
    fresh.generation !== app.generation ||
    fresh.name !== app.name
  )
    throw new Error("The application changed. Refresh and review it again.");
  if (edit.kind === "rename" && !permitted(current, app.id, "apps:delete"))
    throw new Error("Renaming recreates this environment and needs apps:delete.");
  if (
    edit.kind === "repository" &&
    !edit.wasSyncing &&
    edit.value !== null &&
    edit.value.sync.mode !== "off" &&
    !permitted(current, app.id, "apps:deploy")
  )
    throw new Error("Turning on deploy on push needs apps:deploy.");
  if ("env" in edit) {
    const env = fresh.environments.find((row) => row.id === edit.env.id);
    if (
      env?.application_id !== app.id ||
      env.kind?.type === "preview" ||
      env.delete_intent ||
      env.name !== edit.env.name ||
      env.sync !== edit.env.sync ||
      env.telemetry !== edit.env.telemetry
    )
      throw new Error("The environment changed. Check its current settings.");
  }
  const expected_generation = app.generation;
  const params = {
    path: { id: "env" in edit ? edit.env.id : app.id },
    header: { "Idempotency-Key": key },
  };
  const revision = { ...params, query: { expected_generation } };
  const configuration = { ...params, query: { expected_generation, deploy: false } };
  const request = () => {
    switch (edit.kind) {
      case "create":
        return client.POST("/api/v1/applications/{id}/environments", {
          signal,
          params,
          body: { ...edit.input, expected_generation },
        });
      case "repository":
        return client.PUT("/api/v1/applications/{id}/repository", {
          signal,
          params: configuration,
          body: { value: edit.value },
        });
      case "name":
        return client.PUT("/api/v1/applications/{id}/name", {
          signal,
          params: configuration,
          body: { value: edit.value },
        });
      case "remove": {
        const names = (application: Target["application"]) =>
          application.environments
            .filter((row) => row.kind?.type !== "preview")
            .map((row) => row.name)
            .sort()
            .join(",");
        const environments = names(app);
        if (environments !== names(fresh))
          throw new Error("The environments changed. Check the list again.");
        return client.DELETE("/api/v1/applications/{id}", {
          signal,
          params: { ...params, query: { expected_generation, environments } },
        });
      }
      case "rollback":
      case "visibility": {
        const options = {
          signal,
          params: {
            ...configuration,
            path: { id: app.id, environment: edit.env.name },
          },
        };
        return edit.kind === "visibility"
          ? client.PUT("/api/v1/applications/{id}/environments/{environment}/visibility", {
              ...options,
              body: { value: edit.value },
            })
          : client.PUT("/api/v1/applications/{id}/environments/{environment}/rollback", {
              ...options,
              body: { value: edit.value },
            });
      }
      case "rename":
        return client.POST("/api/v1/environments/{id}/rename", {
          signal,
          params,
          body: { name: edit.name, expected_generation },
        });
      case "delete":
        return client.DELETE("/api/v1/environments/{id}", { params: revision, signal });
      case "sync":
        return client.PUT("/api/v1/environments/{id}/sync", {
          signal,
          params,
          body: { enabled: edit.enabled },
        });
      case "telemetry":
        return client.PUT("/api/v1/environments/{id}/telemetry", {
          signal,
          params,
          body: { granted: edit.enabled },
        });
      case "branch":
        return client.PUT("/api/v1/environments/{id}/branch", {
          signal,
          params,
          body: { expected_generation, branch: edit.branch, commit: edit.commit ?? null },
        });
      case "source":
        return client.PUT("/api/v1/environments/{id}/source", {
          signal,
          params,
          body: { expected_generation, promote_from: edit.source ?? null },
        });
    }
  };
  const result = await settle<Awaited<ReturnType<typeof request>>>(request());
  if (!result.ok) throw failure(result.failure);
  const data = result.data.data;
  if (edit.kind === "repository" || edit.kind === "visibility" || edit.kind === "rollback") {
    if (
      !("generation" in data) ||
      !("application_id" in data) ||
      data.application_id !== app.id ||
      !Number.isSafeInteger(data.generation)
    )
      throw new Error("Check the saved manifest before trying again.");
    return;
  }
  if (
    ("application_id" in data && data.application_id !== app.id) ||
    (edit.kind === "rename" &&
      (!("name" in data) || data.name !== edit.name || data.id === edit.env.id)) ||
    (edit.kind !== "rename" &&
      "env" in edit &&
      ("environment_id" in data ? data.environment_id : "id" in data ? data.id : undefined) !==
        edit.env.id)
  )
    throw new Error("Check the application before trying again.");
}

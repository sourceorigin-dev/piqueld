import { settle, type Client, type Schemas } from "@piqueld/client";
import { permitted, type Target } from "./commands.ts";
import { failure, type Installation } from "./session.ts";

type Stored = Schemas["StoredSecret"];
type Metadata = Schemas["SecretMetadata"];
export type SecretChange =
  | { kind: "value"; name: string; value: string; existing?: Stored }
  | { kind: "access"; secret: Stored; access: Schemas["SecretAccess"] }
  | { kind: "delete"; secret: Metadata; environment?: string }
  | { kind: "regenerate"; secret: Metadata; environment: string };

export async function changeSecret(
  client: Client,
  current: Installation,
  app: Target["application"],
  edit: SecretChange,
  signal: AbortSignal,
) {
  const fresh = current.applications.find((row) => row.id === app.id);
  if (!permitted(current, app.id, "secrets:write"))
    throw new Error("You need secrets:write on this application.");
  if (fresh?.name !== app.name || fresh.delete_intent || fresh.generation !== app.generation)
    throw new Error("The application changed. Review it again.");
  const id = "environment" in edit ? edit.environment : undefined;
  if (
    id !== undefined &&
    !fresh.environments.some(
      (env) => env.id === id && !env.delete_intent && env.kind?.type !== "preview",
    )
  )
    throw new Error("Check the selected environment.");
  const name = edit.kind === "value" ? edit.name : edit.secret.name;
  const path = { id: app.id, name };
  const header = {
    "X-Expected-Generation":
      edit.kind === "value" ? (edit.existing?.generation ?? 0) : edit.secret.generation,
  };
  const request = () => {
    switch (edit.kind) {
      case "value": {
        const before = edit.existing?.access;
        const query =
          before === undefined
            ? { environments: "", previews: false }
            : {
                expected_environments:
                  before.environments === "all" ? "all" : before.environments.only.join(","),
                expected_previews: before.previews === true,
              };
        return client.PUT("/api/v1/applications/{id}/secrets/{name}", {
          params: { path, header, query },
          headers: { "Content-Type": "application/octet-stream" },
          body: edit.value,
          signal,
        });
      }
      case "access":
        return client.PUT("/api/v1/applications/{id}/secrets/{name}/access", {
          params: { path },
          body: { ...edit.access, expected: edit.secret.access },
          signal,
        });
      case "regenerate":
        return client.POST("/api/v1/environments/{id}/secrets/{name}/regenerate", {
          params: { path: { id: edit.environment, name }, header },
          signal,
        });
      case "delete":
        return id === undefined
          ? client.DELETE("/api/v1/applications/{id}/secrets/{name}", {
              params: { path, header },
              signal,
            })
          : client.DELETE("/api/v1/environments/{id}/secrets/{name}", {
              params: { path: { id, name }, header },
              signal,
            });
    }
  };
  const result = await settle<Awaited<ReturnType<typeof request>>>(request());
  if (!result.ok) throw failure(result.failure);
  const data = result.data.data;
  if (typeof data === "boolean" ? !data : data.name !== name)
    throw new Error("Refresh to check the secret before trying again.");
}

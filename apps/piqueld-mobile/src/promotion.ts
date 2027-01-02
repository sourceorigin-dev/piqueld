import { settle, type Client, type Schemas } from "@piqueld/client";

import type { Target } from "./commands.ts";
import { validDeploymentId } from "./deployments.ts";
import { envelope, failure } from "./session.ts";

export interface Review {
  deployment: string | null;
  release: string;
  images: Schemas["ReleaseAvailability"]["state"] | "unknown";
  fields: string[];
  volumes: string[];
  warnings: string[];
  blocked: boolean;
}

export async function plan(
  client: Client,
  signal: AbortSignal,
  { application, environment }: Target,
  release: string | undefined,
): Promise<Review> {
  const result = await settle(
    client.POST("/api/v1/environments/{id}/promote/plan", {
      signal,
      params: { path: { id: environment.id } },
      body: release === undefined ? {} : { release },
    }),
  );
  if (!result.ok) throw failure(result.failure);
  const data = envelope(result.data);
  const candidate = data?.release;
  if (
    data?.application_id !== application.id ||
    data.generation !== application.generation ||
    candidate?.release.application_id !== application.id ||
    !validDeploymentId(candidate.release.id) ||
    environment.source.type !== "promoted" ||
    (release === undefined
      ? candidate.origin.type !== "promotion" ||
        candidate.origin.environment !== environment.source.environment ||
        !validDeploymentId(candidate.origin.deployment)
      : candidate.origin.type !== "release" || candidate.release.id !== release)
  )
    throw new Error(
      "The source or application changed. Refresh the environment to review the latest plan.",
    );
  const images = candidate.release.availability?.state ?? "unknown";
  return {
    deployment: candidate.origin.type === "promotion" ? candidate.origin.deployment : null,
    release: candidate.release.id,
    images,
    fields: data.changes.map((change) => change.field),
    volumes: candidate.new_volumes,
    warnings: [
      ...candidate.secrets.map(
        (item) => `The secret ${item.secret} is ${item.problem.replaceAll("_", " ")}`,
      ),
      ...data.plan.diagnostics.map((item) => item.message),
    ],
    blocked:
      images === "unavailable" ||
      images === "unknown" ||
      candidate.secrets.length > 0 ||
      data.plan.diagnostics.some((item) => item.blocking),
  };
}

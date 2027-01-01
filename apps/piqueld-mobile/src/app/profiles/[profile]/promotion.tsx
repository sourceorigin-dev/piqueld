import { settle, type Client } from "@piqueld/client";

import { useLocalSearchParams } from "expo-router";
import { Read, Unavailable, useSelection } from "../../../browse.tsx";
import type { Target } from "../../../commands.ts";
import { Controls } from "../../../controls.tsx";
import { validDeploymentId } from "../../../deployments.ts";
import { ProfileScreen, type ViewProfile } from "../../../profileScreen.tsx";
import { availability } from "../../../releases.tsx";
import { sampleReleases } from "../../../sample.ts";
import { envelope, failure } from "../../../session.ts";
import { Row, Section } from "../../../ui.tsx";

interface Review {
  deployment: string | null;
  release: string;
  images: keyof typeof availability;
  fields: string[];
  volumes: string[];
  warnings: string[];
  blocked: boolean;
}

async function plan(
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
      ...candidate.secrets.map((item) => `${item.secret} • ${item.problem.replaceAll("_", " ")}`),
      ...data.plan.diagnostics.map((item) => item.message),
    ],
    blocked:
      images === "unavailable" ||
      images === "unknown" ||
      candidate.secrets.length > 0 ||
      data.plan.diagnostics.some((item) => item.blocking),
  };
}

export default function Promotion() {
  return <ProfileScreen content={Content} />;
}

function Content({ profile }: { profile: ViewProfile }) {
  const { release } = useLocalSearchParams<{ release?: string }>();
  const { application, environment } = useSelection(profile);
  if (application === undefined || environment === undefined) return <Unavailable />;
  const target = { application, environment };
  const source = environment.source;
  const from =
    source.type === "promoted"
      ? application.environments.find((env) => env.id === source.environment)
      : undefined;
  if (
    from === undefined ||
    from.delete_intent ||
    (release !== undefined && !validDeploymentId(release))
  )
    return <Unavailable />;
  const sample =
    profile.origin === undefined && release !== undefined
      ? sampleReleases(application).find((item) => item.id === release)
      : undefined;
  if (profile.origin === undefined && release !== undefined && sample === undefined)
    return <Unavailable />;
  return (
    <Read<Review>
      profile={profile}
      label="promotion plan"
      resource={`promotion/${environment.id}/${String(application.generation)}/${release ?? ""}`}
      sensitive
      load={(client, signal) => plan(client, signal, target, release)}
      sample={() => ({
        deployment: release === undefined ? "op-billing-staging-5" : null,
        release: release ?? "release-5",
        images: sample?.state ?? "present",
        fields: ["services.api.image", "services.api.replicas"],
        volumes: ["cache"],
        warnings: [],
        blocked: false,
      })}
    >
      {(review) => (
        <>
          <Section
            title={`${application.name} • ${review.deployment === null ? "Release" : from.name} → ${environment.name}`}
          >
            {review.deployment === null ? null : (
              <Row title="Source deployment" detail={review.deployment} />
            )}
            <Row title="Release" detail={review.release} />
            <Row
              title="Images"
              value={availability[review.images]}
              tone={review.images === "present" ? "ok" : "warn"}
            />
          </Section>
          <Section title="Changed fields">
            <Row
              title={review.fields.length > 0 ? review.fields.join("\n") : "No manifest changes"}
            />
            {review.volumes.length > 0 ? (
              <Row title="New empty volumes" detail={review.volumes.join(", ")} />
            ) : null}
          </Section>
          {review.warnings.length === 0 ? null : (
            <Section title="Warnings">
              <Row title={review.warnings.join("\n")} />
            </Section>
          )}
          {review.blocked ? (
            <Row
              title="Promotion blocked"
              detail="Check the images, secrets and warnings before continuing."
            />
          ) : (
            <Controls
              profile={profile}
              {...target}
              promotion={{
                promote: review.deployment === null ? "release" : { deployment: review.deployment },
                source: from.id,
                name: from.name,
                release: review.release,
              }}
            />
          )}
        </>
      )}
    </Read>
  );
}

import { useLocalSearchParams } from "expo-router";
import { Read, Unavailable, useSelection } from "@/browse.tsx";
import { plan, type Review } from "@/promotion.ts";
import { PromotionControls } from "@/controls.tsx";
import { validDeploymentId } from "@/deployments.ts";
import { ProfileScreen, type ViewProfile } from "@/profileScreen.tsx";
import { availability } from "@/releases.tsx";
import { sampleReleases } from "@/sample.ts";
import { Headline, Row, Section } from "@/ui.tsx";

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
      ? sampleReleases(application, profile.simulation.deployments).find(
          (item) => item.id === release,
        )
      : undefined;
  if (profile.origin === undefined && release !== undefined && sample === undefined)
    return <Unavailable />;
  return (
    <Read<Review>
      profile={profile}
      label="promotion plan"
      resource={`promotion/${environment.id}/${String(application.generation)}/${release ?? ""}`}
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
          <Headline
            title={`${review.deployment === null ? "An earlier release" : from.name} to ${environment.name}`}
            tone={review.blocked ? "bad" : review.warnings.length > 0 ? "warn" : "pending"}
            detail={
              review.blocked
                ? "Something below has to be fixed before this can be promoted."
                : "Runs the same images, without building again."
            }
          />
          {review.warnings.length === 0 ? null : (
            <Section title="Problems">
              {review.warnings.map((warning, index) => (
                <Row key={index} title={warning} />
              ))}
            </Section>
          )}
          <Section title="Changes">
            {review.fields.length === 0 ? <Row title="No configuration changes" /> : null}
            {review.fields.map((field) => (
              <Row key={field} title={field} />
            ))}
            {review.volumes.length > 0 ? (
              <Row title="New empty volumes" detail={review.volumes.join(", ")} />
            ) : null}
          </Section>
          <Section title="Release">
            <Row
              title="Images"
              value={availability[review.images]}
              tone={review.images === "present" ? "ok" : "warn"}
            />
            <Row title="Release" code detail={review.release} />
            {review.deployment === null ? null : (
              <Row title="Deployment" code detail={review.deployment} />
            )}
          </Section>
          {review.blocked ? null : (
            <PromotionControls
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

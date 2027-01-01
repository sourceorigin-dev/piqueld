import { Captured } from "../../../../../../manifest.tsx";
import { Stack } from "expo-router";

import {
  ActivityLink,
  LogLink,
  deploymentLink,
  PageActions,
  Read,
  Unavailable,
  useSelection,
} from "../../../../../../browse.tsx";
import { Controls } from "../../../../../../controls.tsx";
import { Timeline } from "../../../../../../timeline.tsx";
import { inspect, validDeploymentId, type Detail } from "../../../../../../deployments.ts";
import { failureSummary, outcome } from "../../../../../../deploymentStatus.ts";
import { ProfileScreen, type ViewProfile } from "../../../../../../profileScreen.tsx";
import { sampleDeployments } from "../../../../../../sample.ts";
import { Headline, Loading, Row, Section } from "../../../../../../ui.tsx";

export default function Deployment() {
  return <ProfileScreen content={Content} />;
}

function Content({ profile }: { profile: ViewProfile }) {
  const { application, environment, deployment, pending } = useSelection(profile);
  if (pending) return <Loading label="preview" />;
  if (application === undefined || environment === undefined || !validDeploymentId(deployment))
    return <Unavailable />;
  return (
    <>
      {profile.origin === undefined ? (
        <Stack.Screen options={{ title: "Sample deployment" }} />
      ) : null}
      <Read<Detail | undefined>
        profile={profile}
        label="deployment"
        interval={(detail) =>
          detail?.operation.state === "running" || detail?.operation.state === "requested"
            ? 5000
            : false
        }
        resource={`deployment/${environment.id}/${deployment}`}
        load={(client, signal) => inspect(client, signal, environment.id, deployment)}
        sample={() =>
          sampleDeployments(environment).find((item) => item.operation.id === deployment)
        }
      >
        {(detail) => {
          if (detail === undefined) return <Unavailable />;
          const { operation, git_sha } = detail;
          const result = outcome(operation.state);
          const origin = detail.origin;
          const source =
            origin?.type === "promotion"
              ? application.environments.find((env) => env.id === origin.environment)
              : environment;
          return (
            <>
              <Headline
                title={result.label}
                tone={result.tone}
                detail={
                  operation.state === "failed"
                    ? failureSummary(operation)
                    : `Updated ${new Date(operation.updated_at_ms).toLocaleString()}`
                }
              />
              <Section title={`${application.name} / ${environment.name}`}>
                <Row
                  title={`Revision ${String(operation.generation)}`}
                  detail={new Date(operation.created_at_ms).toLocaleString()}
                  {...(operation.attempt > 0
                    ? { value: `Attempt ${String(operation.attempt)}` }
                    : {})}
                />
                {typeof git_sha === "string" ? <Row title="Git commit" detail={git_sha} /> : null}
                {typeof detail.release === "string" ? (
                  <Row title="Release" detail={detail.release} />
                ) : null}
                {origin?.type === "promotion" || origin?.type === "restore" ? (
                  <Row
                    title={
                      origin.type === "promotion"
                        ? `Promoted from ${source?.name ?? origin.environment}`
                        : "Restored from"
                    }
                    detail={origin.deployment}
                    {...(source !== undefined &&
                    validDeploymentId(origin.deployment) &&
                    origin.deployment !== operation.id
                      ? deploymentLink(profile.id, application.id, source.id, origin.deployment)
                      : {})}
                  />
                ) : null}
                {origin?.type === "restore" &&
                typeof origin.rolled_back === "string" &&
                validDeploymentId(origin.rolled_back) ? (
                  <Row
                    title="Rolled back"
                    detail={origin.rolled_back}
                    {...deploymentLink(
                      profile.id,
                      application.id,
                      environment.id,
                      origin.rolled_back,
                    )}
                  />
                ) : null}
                {origin?.type === "local" ? (
                  <Row title="Local snapshot" detail={origin.commit} />
                ) : null}
              </Section>
              {operation.state === "failed" ? (
                <Section>
                  <LogLink profile={profile.id} environment={environment} />
                  <ActivityLink id={profile.id} environment={environment} builds />
                </Section>
              ) : null}
              <Timeline detail={detail} profile={profile} />
              <Captured profile={profile} application={application} detail={detail} />
              <Controls
                profile={profile}
                application={application}
                environment={environment}
                detail={detail}
              />
              <Section>
                <Row
                  title="Inspect environment"
                  icon="waveform.path.ecg"
                  detail="Runtime, logs and deployment history"
                  {...deploymentLink(profile.id, application.id, environment.id)}
                />
              </Section>
            </>
          );
        }}
      </Read>
      <PageActions
        profile={profile}
        application={application.id}
        environment={environment}
        deployment={deployment}
      />
    </>
  );
}

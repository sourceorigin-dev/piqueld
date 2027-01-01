import {
  deploymentLink,
  Dashboard,
  Read,
  Unavailable,
  useSelection,
} from "../../../../../../browse.tsx";
import { inspect, validDeploymentId, type Detail } from "../../../../../../deployments.ts";
import { failureSummary, outcome, stepName } from "../../../../../../deploymentStatus.ts";
import { ProfileScreen, type ViewProfile } from "../../../../../../profileScreen.tsx";
import { sampleDeployments } from "../../../../../../sample.ts";
import { Headline, Row, Section } from "../../../../../../ui.tsx";

export default function Deployment() {
  return <ProfileScreen content={Content} />;
}

function Content({ profile }: { profile: ViewProfile }) {
  const { application, environment, deployment } = useSelection(profile);
  if (application === undefined || environment === undefined || !validDeploymentId(deployment))
    return <Unavailable />;
  return (
    <>
      <Read<Detail | undefined>
        profile={profile}
        label="deployment"
        resource={`deployment/${environment.id}/${deployment}`}
        load={(client, signal) => inspect(client, signal, environment.id, deployment)}
        sample={() =>
          sampleDeployments(environment).find((item) => item.operation.id === deployment)
        }
      >
        {(detail) => {
          if (detail === undefined) return <Unavailable />;
          const { operation, steps, git_sha } = detail;
          const result = outcome(operation.state);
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
              </Section>
              <Section>
                <Row
                  title="Inspect environment"
                  icon="waveform.path.ecg"
                  detail="Runtime, logs and deployment history"
                  {...deploymentLink(profile.id, application.id, environment.id)}
                />
              </Section>
              <Section title="Steps">
                {steps === undefined ? (
                  <Row title="Step history unavailable" />
                ) : steps.length === 0 ? (
                  <Row title="No steps recorded" />
                ) : (
                  steps.map(({ phase, resource, state }, index) => (
                    <Row
                      key={index}
                      title={stepName(phase)}
                      {...(typeof resource === "string" ? { detail: resource } : {})}
                      value={outcome(state).label}
                      tone={outcome(state).tone}
                    />
                  ))
                )}
              </Section>
            </>
          );
        }}
      </Read>
      <Dashboard
        profile={profile}
        application={application.id}
        environment={environment}
        deployment={deployment}
      />
    </>
  );
}

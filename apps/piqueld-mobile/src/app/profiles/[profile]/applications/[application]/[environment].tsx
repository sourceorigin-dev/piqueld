import { router } from "expo-router";

import { Read, Unavailable, useSelection } from "../../../../../browse.tsx";
import { recent } from "../../../../../deployments.ts";
import { optionalText, outcome, running } from "../../../../../deploymentStatus.ts";
import { ProfileScreen, type ViewProfile } from "../../../../../profileScreen.tsx";
import { sampleDeployments } from "../../../../../sample.ts";
import { Row, Section } from "../../../../../ui.tsx";

export default function Environment() {
  return <ProfileScreen content={Content} />;
}

function Content({ profile }: { profile: ViewProfile }) {
  const { application, environment } = useSelection(profile);
  if (application === undefined || environment === undefined) return <Unavailable />;
  const status = running(environment);
  const health = optionalText(environment.status?.runtime_health);
  const params = { profile: profile.id, application: application.id, environment: environment.id };
  return (
    <>
      <Section title={application.name}>
        <Row title={environment.name} value={status.label} tone={status.tone} />
        {health !== null ? <Row title="Runtime health" detail={health} /> : null}
      </Section>
      <Read
        profile={profile}
        environment={environment}
        load={(client, signal) => recent(client, signal, environment.id)}
        sample={() => sampleDeployments(environment)}
      >
        {(deployments) => (
          <Section title="Recent deployments">
            {deployments.length === 0 ? <Row title="No deployments yet" /> : null}
            {deployments.map(({ operation, git_sha, current_target }) => {
              const result = outcome(operation.state);
              const revision = typeof git_sha === "string" ? ` · ${git_sha.slice(0, 8)}` : "";
              return (
                <Row
                  key={operation.id}
                  title={`Revision ${String(operation.generation)}${revision}`}
                  detail={
                    new Date(operation.created_at_ms).toLocaleString() +
                    (current_target ? "\nCurrent target" : "")
                  }
                  value={result.label}
                  tone={result.tone}
                  hint="Shows the deployment result and steps"
                  onPress={() => {
                    router.push({
                      pathname:
                        "/profiles/[profile]/applications/[application]/[environment]/[deployment]",
                      params: { ...params, deployment: operation.id },
                    });
                  }}
                />
              );
            })}
          </Section>
        )}
      </Read>
    </>
  );
}

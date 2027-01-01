import { Stack, router } from "expo-router";
import { useState } from "react";
import { Controls } from "../../../../../controls.tsx";
import { Traffic } from "../../../../../traffic.tsx";
import { Logs } from "../../../../../logs.tsx";
import { Filters } from "../../../../../filters.tsx";
import { Runtime } from "../../../../../runtime.tsx";
import {
  ActivityLink,
  Dashboard,
  deploymentLink,
  Read,
  Unavailable,
  useSelection,
} from "../../../../../browse.tsx";
import { recent } from "../../../../../deployments.ts";
import { optionalText, outcome, running } from "../../../../../deploymentStatus.ts";
import { ProfileScreen, type ViewProfile } from "../../../../../profileScreen.tsx";
import { sampleDeployments } from "../../../../../sample.ts";
import { Headline, Row, Section } from "../../../../../ui.tsx";

const tabs = ["Deployments", "Runtime", "Logs", "Traffic"] as const;

export default function Environment() {
  return <ProfileScreen content={Content} />;
}

function Content({ profile }: { profile: ViewProfile }) {
  const [tab, setTab] = useState<(typeof tabs)[number]>("Deployments");
  const { application, environment } = useSelection(profile);
  if (application === undefined || environment === undefined) return <Unavailable />;
  const status = running(environment);
  const health = optionalText(environment.status?.runtime_health);
  return (
    <>
      <Stack.Screen options={{ title: application.name }} />
      <Headline
        title={environment.name}
        tone={status.tone}
        detail={[status.label, health].filter(Boolean).join(" • ")}
      />
      <Filters choices={tabs} value={tab} onChange={setTab} />
      {tab === "Traffic" ? (
        <Traffic profile={profile} environment={environment} />
      ) : tab === "Logs" ? (
        <Logs profile={profile} environment={environment} />
      ) : tab === "Runtime" ? (
        <Runtime profile={profile} environment={environment} />
      ) : (
        <Read
          profile={profile}
          label="deployments"
          resource={`deployments/${environment.id}`}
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
                    {...deploymentLink(profile.id, application.id, environment.id, operation.id)}
                  />
                );
              })}
            </Section>
          )}
        </Read>
      )}
      <Section>
        {environment.source.type === "promoted" && tab === "Deployments" ? (
          <Row
            icon="arrow.up.circle"
            title="Review promotion"
            hint="Plans a promotion without changing the environment"
            onPress={() => {
              router.push({
                pathname: "/profiles/[profile]/promotion",
                params: {
                  profile: profile.id,
                  application: application.id,
                  environment: environment.id,
                },
              });
            }}
          />
        ) : null}
        <ActivityLink id={profile.id} environment={environment} />
      </Section>
      {tab === "Deployments" ? (
        <Controls profile={profile} application={application} environment={environment} />
      ) : null}
      <Dashboard profile={profile} application={application.id} environment={environment} />
    </>
  );
}

import { settle, type Schemas } from "@piqueld/client";
import { Stack } from "expo-router";

import { Read, Unavailable, deploymentLink, LogLink } from "./browse.tsx";
import { DashboardLinks } from "./dashboard.tsx";
import { validDeploymentId } from "./deployments.ts";
import { Events } from "./events.tsx";
import type { ViewProfile } from "./profileScreen.tsx";
import { sampleEvents } from "./sample.ts";
import { failure } from "./session.ts";
import { Headline, Row, Section } from "./ui.tsx";

export function Diagnostic({ profile, id }: { profile: ViewProfile; id: string }) {
  return (
    <>
      <Stack.Screen options={{ title: "Diagnostic" }} />
      <Read<Schemas["Event"] | undefined>
        profile={profile}
        sensitive
        resource={"diagnostic/" + id}
        label="diagnostic"
        sample={() => sampleEvents.find((event) => event.diagnostic?.id === id)}
        load={async (client, signal) => {
          const result = await settle(
            client.GET("/api/v1/diagnostics/{id}", { signal, params: { path: { id } } }),
          );
          if (!result.ok) throw failure(result.failure);
          const event = result.data.data;
          if (event.diagnostic?.id !== id)
            throw new Error("The returned diagnostic didn’t match this event.");
          return event;
        }}
      >
        {(event) => {
          const diagnostic = event?.diagnostic;
          if (event === undefined || diagnostic === undefined || diagnostic === null)
            return <Unavailable />;
          const app = profile.applications.find((row) => row.id === event.application_id);
          const env = app?.environments.find((row) => row.id === event.environment_id);
          const operation = event.operation_id;
          return (
            <>
              <Headline title={diagnostic.summary} tone="bad" detail={diagnostic.code} />
              <Section title={diagnostic.retryable ? "Retryable" : "Needs attention"}>
                <Row title="What to do" detail={diagnostic.next_action} />
                {diagnostic.causes.map((cause, index) => (
                  <Row key={index} title={`Cause ${String(index + 1)}`} detail={cause} />
                ))}
              </Section>
              {app !== undefined && env !== undefined ? (
                <Section title={app.name + " / " + env.name}>
                  <LogLink profile={profile.id} environment={env} />
                  {validDeploymentId(operation) &&
                  !(
                    env.latest_operation?.id === operation && env.latest_operation.kind === "delete"
                  ) ? (
                    <Row
                      title="Inspect deployment"
                      icon="clock"
                      {...deploymentLink(profile.id, app.id, env.id, operation)}
                    />
                  ) : null}
                  <Row
                    title="Open environment"
                    icon="waveform.path.ecg"
                    {...deploymentLink(profile.id, app.id, env.id)}
                  />
                </Section>
              ) : null}
              <Section title="Context">
                <Row title="Recorded" detail={new Date(event.created_at_ms).toLocaleString()} />
                <Row title="Diagnostic ID" detail={id} />
                {typeof event.attempt === "number" ? (
                  <Row title="Attempt" value={String(event.attempt)} />
                ) : null}
                {typeof event.action_id === "string" ? (
                  <Row title="Action" detail={event.action_id} />
                ) : null}
                {typeof event.request_id === "string" ? (
                  <Row title="Request ID" detail={event.request_id} />
                ) : null}
                {typeof operation === "string" ? (
                  <Row title="Operation" detail={operation} />
                ) : null}
              </Section>
              {typeof operation === "string" ? (
                <Events profile={profile} environment={env} operation={operation} current={id} />
              ) : null}
              <DashboardLinks
                profile={profile}
                links={{ "Open diagnostic": "/dashboard/errors/" + encodeURIComponent(id) }}
              />
            </>
          );
        }}
      </Read>
    </>
  );
}

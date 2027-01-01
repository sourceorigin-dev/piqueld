import { settle, type Schemas } from "@piqueld/client";
import { router } from "expo-router";

import { Read, Unavailable, deploymentLink, LogLink } from "./browse.tsx";
import { validDeploymentId } from "./deployments.ts";
import type { ViewProfile } from "./profileScreen.tsx";
import { sampleEvents } from "./sample.ts";
import { failure } from "./session.ts";
import { dateTime } from "./time.ts";
import { Headline, Row, Section } from "./ui.tsx";

export function Diagnostic({ profile, id }: { profile: ViewProfile; id: string }) {
  return (
    <>
      <Read<Schemas["Event"] | undefined>
        profile={profile}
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
              <Section {...(diagnostic.retryable ? { footer: "Trying again may be enough." } : {})}>
                <Row title="What to do" detail={diagnostic.next_action} />
                {diagnostic.causes.map((cause, index) => (
                  <Row
                    key={index}
                    title={diagnostic.causes.length === 1 ? "Cause" : `Cause ${String(index + 1)}`}
                    detail={cause}
                  />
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
                <Row title="Recorded" value={dateTime(event.created_at_ms)} />
                <Row title="Diagnostic" code detail={id} />
                {typeof event.attempt === "number" ? (
                  <Row title="Attempt" value={String(event.attempt)} />
                ) : null}
                {typeof event.action_id === "string" ? (
                  <Row title="Action" code detail={event.action_id} />
                ) : null}
                {typeof event.request_id === "string" ? (
                  <Row title="Request" code detail={event.request_id} />
                ) : null}
                {typeof operation === "string" ? (
                  <Row title="Operation" code detail={operation} />
                ) : null}
              </Section>
              {typeof operation === "string" ? (
                <Section>
                  <Row
                    title="Events around it"
                    icon="list.bullet.rectangle"
                    onPress={() => {
                      router.push({
                        pathname: "/profiles/[profile]/events",
                        params: { profile: profile.id, operation },
                      });
                    }}
                  />
                </Section>
              ) : null}
            </>
          );
        }}
      </Read>
    </>
  );
}

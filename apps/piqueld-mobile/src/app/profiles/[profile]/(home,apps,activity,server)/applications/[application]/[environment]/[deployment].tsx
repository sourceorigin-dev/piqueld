import { router, Stack, useLocalSearchParams } from "expo-router";

import { deploymentLink, Shown, Unavailable } from "@/browse.tsx";
import { DeploymentControls } from "@/controls.tsx";
import { revisionName, useDeployment } from "@/deploymentList.tsx";
import { validDeploymentId, type Detail } from "@/deployments.ts";
import { failureDetail, outcome } from "@/deploymentStatus.ts";
import { EnvironmentScreen, type EnvironmentProps } from "@/environment.tsx";
import { HeaderItems, shareAction } from "@/header.tsx";
import { Attempts, Timeline } from "@/timeline.tsx";
import { dateTime, duration, since } from "@/time.ts";
import { Headline, Row, Section, Tiles } from "@/ui.tsx";

export default function Deployment() {
  return <EnvironmentScreen content={Content} />;
}

/** When a deployment started, and how long it took or has run for. */
function timing({ operation }: Detail) {
  const { created_at_ms: start, updated_at_ms: end, state } = operation;
  const pending = outcome(state).tone === "pending";
  return pending
    ? `Started ${since(start)}, running for ${duration(Math.max(0, Date.now() - start))}`
    : `${dateTime(start)}, took ${duration(Math.max(0, end - start))}`;
}

function Content(props: EnvironmentProps) {
  const { profile, application, environment } = props;
  const { deployment: id } = useLocalSearchParams<{ deployment: string }>();
  const reply = useDeployment(props, id);
  const params = {
    profile: profile.id,
    application: application.id,
    environment: environment.id,
  };
  return (
    <>
      <Stack.Screen options={{ title: `${application.name} / ${environment.name}` }} />
      <HeaderItems
        items={[
          {
            title: "Deployment actions",
            icon: "ellipsis",
            items: [
              {
                title: "Open environment",
                icon: "square.stack.3d.up",
                run: deploymentLink(profile.id, application.id, environment.id).onPress,
              },
              shareAction(profile, application.id, environment, id),
            ],
          },
        ]}
      />
      <Shown reply={reply} label="deployment">
        {(detail) => {
          if (detail === undefined) return <Unavailable />;
          const { operation } = detail;
          const result = outcome(operation.state);
          const failed = operation.state === "failed";
          return (
            <>
              <Headline
                title={result.label}
                tone={result.tone}
                detail={`${revisionName(detail)}\n${timing(detail)}`}
              />
              {failed ? (
                <Section title="What went wrong">
                  <Row {...failureDetail(operation)} />
                </Section>
              ) : null}
              {failed ? (
                <Tiles
                  tiles={[
                    {
                      title: "Service logs",
                      icon: "text.alignleft",
                      onPress: () => {
                        router.push({
                          pathname:
                            "/profiles/[profile]/applications/[application]/[environment]/logs",
                          params,
                        });
                      },
                    },
                    {
                      title: "Build output",
                      icon: "hammer",
                      onPress: () => {
                        router.push({
                          pathname: "/profiles/[profile]/activity",
                          params: { ...params, view: "builds" },
                        });
                      },
                    },
                  ]}
                />
              ) : null}
              <DeploymentControls {...props} detail={detail} />
              <Timeline steps={detail.steps} />
              <Attempts profile={profile} operation={operation} />
              <Origin {...props} detail={detail} />
              <Section>
                <Row
                  title="Configuration"
                  icon="doc.text"
                  hint="Shows the manifest and values captured for this deployment"
                  onPress={() => {
                    router.push({
                      pathname:
                        "/profiles/[profile]/applications/[application]/[environment]/[deployment]/configuration",
                      params: { ...params, deployment: id },
                    });
                  }}
                />
                <Row
                  title="Events"
                  icon="list.bullet.rectangle"
                  hint="Shows all attempts and diagnostics"
                  onPress={() => {
                    router.push({
                      pathname: "/profiles/[profile]/activity",
                      params: { profile: profile.id, operation: operation.id },
                    });
                  }}
                />
              </Section>
            </>
          );
        }}
      </Shown>
    </>
  );
}

/** Which commit, release or earlier deployment this one came from. */
function Origin({
  profile,
  application,
  environment,
  detail: { operation, origin, git_sha, release },
}: EnvironmentProps & { detail: Detail }) {
  const source =
    origin?.type === "promotion"
      ? application.environments.find((env) => env.id === origin.environment)
      : environment;
  const link = (id: string, env = environment) =>
    validDeploymentId(id) && id !== operation.id
      ? deploymentLink(profile.id, application.id, env.id, id)
      : {};
  return (
    <Section title="Source">
      {typeof git_sha === "string" ? <Row title="Commit" code detail={git_sha} /> : null}
      {typeof release === "string" ? <Row title="Release" code detail={release} /> : null}
      {origin?.type === "promotion" ? (
        <Row
          title={`Promoted from ${source?.name ?? origin.environment}`}
          code
          detail={origin.deployment}
          {...(source === undefined ? {} : link(origin.deployment, source))}
        />
      ) : null}
      {origin?.type === "restore" ? (
        <Row title="Restored from" code detail={origin.deployment} {...link(origin.deployment)} />
      ) : null}
      {origin?.type === "restore" && typeof origin.rolled_back === "string" ? (
        <Row title="Rolled back" code detail={origin.rolled_back} {...link(origin.rolled_back)} />
      ) : null}
      {origin?.type === "local" ? (
        <Row title="Local changes on" code detail={origin.commit} />
      ) : null}
      <Row title="Deployment" code detail={operation.id} />
    </Section>
  );
}

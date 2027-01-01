import { router } from "expo-router";

import { deploymentLink, useRead } from "./browse.tsx";
import {
  deploymentLimit,
  history,
  inspect,
  validDeploymentId,
  type DeploymentPage,
  type Detail,
} from "./deployments.ts";
import { outcome, running } from "./deploymentStatus.ts";
import type { EnvironmentProps } from "./environment.tsx";
import { List, usePages } from "./list.tsx";
import { sampleDeployments } from "./sample.ts";
import { ResourceUnavailable } from "./session.ts";
import { clock, day, duration, since } from "./time.ts";
import { Empty, Row, Section, TextButton } from "./ui.tsx";

type Deployment = DeploymentPage["items"][number];

function useDeployments({ profile, environment }: EnvironmentProps) {
  return usePages<Deployment>({
    profile,
    resource: `deployments/${environment.id}`,
    sample: () => sampleDeployments(environment),
    load: async (client, signal, cursor) => {
      const { items, next_cursor } = await history(client, signal, environment.id, cursor);
      return { items, next: next_cursor };
    },
    ...(running(environment).tone === "pending" ? { interval: 4000 } : {}),
  });
}

/** Read one deployment and its steps, every couple of seconds until it ends. */
export function useDeployment({ profile, environment }: EnvironmentProps, id: string) {
  return useRead<Detail | undefined>({
    profile,
    resource: `deployment/${environment.id}/${id}`,
    interval: (detail) =>
      detail !== undefined && outcome(detail.operation.state).tone === "pending" ? 2000 : false,
    sample: () => sampleDeployments(environment).find(({ operation }) => operation.id === id),
    load: (client, signal) => {
      if (!validDeploymentId(id)) throw new ResourceUnavailable("This deployment doesn’t exist.");
      return inspect(client, signal, environment.id, id);
    },
  });
}

/** A revision, and the commit it was built from. */
export function revisionName({ operation, git_sha }: Pick<Deployment, "operation" | "git_sha">) {
  const revision = `Revision ${String(operation.generation)}`;
  return typeof git_sha === "string" ? `${revision}, ${git_sha.slice(0, 8)}` : revision;
}

function DeploymentRow({
  deployment,
  when,
  ...target
}: EnvironmentProps & { deployment: Deployment; when: string }) {
  const { operation, current_target, origin } = deployment;
  const status = outcome(operation.state);
  const took = operation.updated_at_ms - operation.created_at_ms;
  const finished = status.tone !== "pending" && took > 0;
  return (
    <Row
      title={revisionName(deployment)}
      value={current_target && status.tone === "ok" ? "Current" : status.label}
      tone={status.tone}
      detail={[
        when,
        finished ? `took ${duration(took)}` : null,
        origin?.type === "restore"
          ? "restored"
          : origin?.type === "promotion"
            ? "promoted"
            : origin?.type === "local"
              ? "from local changes"
              : null,
      ]
        .filter(Boolean)
        .join(", ")}
      {...(validDeploymentId(operation.id)
        ? deploymentLink(
            target.profile.id,
            target.application.id,
            target.environment.id,
            operation.id,
          )
        : {})}
    />
  );
}

/** How many deployments an environment’s own screen shows. */
const RECENT = Math.min(3, deploymentLimit);

/** The latest few deployments, with a way to all of them. */
export function RecentDeployments(props: EnvironmentProps) {
  const { items, error } = useDeployments(props);
  const { profile, application, environment } = props;
  return (
    <Section
      title="Deployments"
      {...(items !== undefined && items.length > RECENT
        ? {
            action: (
              <TextButton
                title="Show all"
                onPress={() => {
                  router.push({
                    pathname:
                      "/profiles/[profile]/applications/[application]/[environment]/deployments",
                    params: {
                      profile: profile.id,
                      application: application.id,
                      environment: environment.id,
                    },
                  });
                }}
              />
            ),
          }
        : {})}
    >
      {items === undefined ? (
        error === null ? (
          <Row title="Reading deployments" busy />
        ) : (
          <Row title="Deployments unavailable" detail={error.message} />
        )
      ) : items.length === 0 ? (
        <Row title="Not deployed yet" />
      ) : (
        items
          .slice(0, RECENT)
          .map((deployment) => (
            <DeploymentRow
              key={deployment.operation.id}
              {...props}
              deployment={deployment}
              when={`Started ${since(deployment.operation.created_at_ms)}`}
            />
          ))
      )}
    </Section>
  );
}

/** Every deployment of an environment, newest first. */
export function Deployments(props: EnvironmentProps) {
  return (
    <List
      pages={useDeployments(props)}
      label="deployments"
      rowKey={({ operation }) => operation.id}
      group={({ operation }) => day(operation.created_at_ms)}
      empty={<Empty icon="clock" title="Not deployed yet" />}
      row={(deployment) => (
        <DeploymentRow
          {...props}
          deployment={deployment}
          when={clock(deployment.operation.created_at_ms)}
        />
      )}
    />
  );
}

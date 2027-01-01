import { deploymentLink, useRead } from "./browse.tsx";
import { inspect, recent, validDeploymentId, type Deployment, type Detail } from "./deployments.ts";
import { outcome, running } from "./deploymentStatus.ts";
import type { EnvironmentProps } from "./environment.tsx";
import { sampleDeployments } from "./sample.ts";
import { ResourceUnavailable } from "./session.ts";
import { duration, since } from "./time.ts";
import { Row, Section } from "./ui.tsx";

function useDeployments({ profile, environment }: EnvironmentProps) {
  return useRead<Deployment[]>({
    profile,
    resource: `deployments/${environment.id}`,
    interval: () => (running(environment).tone === "pending" ? 4000 : false),
    sample: () => sampleDeployments(environment),
    load: (client, signal) => recent(client, signal, environment.id),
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

function DeploymentRow({ deployment, ...target }: EnvironmentProps & { deployment: Deployment }) {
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
        `Started ${since(operation.created_at_ms)}`,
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

/** The latest deployments. */
export function RecentDeployments(props: EnvironmentProps) {
  const { data: items, error } = useDeployments(props);
  return (
    <Section title="Deployments">
      {items === undefined ? (
        error === null ? (
          <Row title="Reading deployments" busy />
        ) : (
          <Row title="Deployments unavailable" detail={error.message} />
        )
      ) : items.length === 0 ? (
        <Row title="Not deployed yet" />
      ) : (
        items.map((deployment) => (
          <DeploymentRow key={deployment.operation.id} {...props} deployment={deployment} />
        ))
      )}
    </Section>
  );
}

import { PreviewRestore, usePreviewActions } from "./previews.tsx";
import { router } from "expo-router";

import { useChange } from "./change.ts";
import { deploymentLink } from "./browse.tsx";
import type { Detail } from "./deployments.ts";
import { permitted, submit, type Target, type Action, type Promotion } from "./commands.ts";
import type { Action as HeaderAction } from "./header.tsx";
import type { ViewProfile } from "./profileScreen.tsx";
import { dateTime } from "./time.ts";
import { toast } from "./toast.tsx";
import { Button, Row, Section } from "./ui.tsx";

const effect = {
  Promote:
    "Deploy these images with the destination’s settings and secrets. Jobs and migrations can run. Traffic may be interrupted.",
  Deploy:
    "Deploy the saved configuration. This can start a stopped environment, run jobs and migrations, and replace running services. Volumes keep their data.",
  Retry:
    "Reconcile the latest operation. Jobs may run again. A branch that deploys on push can pick up newer commits. Volumes keep their data.",
  Restore:
    "Reuse the captured images and secret versions. Jobs will not run. Volumes and database migrations stay as they are. Check data compatibility first. A push can replace this release.",
  Stop: "Withdraw routes and scale services to zero. Configuration, volumes and secrets stay in place. Automatic deployments pause.",
  Start:
    "Restore replicas and routes. The latest operation can run again, including jobs. Deploying on push can pick up missed commits.",
};

type Props = Target & { profile: ViewProfile };

function useDeploy({ profile, application, environment }: Props) {
  const { pending, confirm: ask, sample } = useChange(profile);
  const editable =
    !application.delete_intent &&
    !environment.delete_intent &&
    environment.kind?.type !== "preview" &&
    (sample || permitted(profile, application.id, "apps:deploy"));
  /** Ask, then act on the environment and follow what it starts. */
  function confirm(action: Action, revision: string) {
    const verb =
      typeof action === "object" ? ("promote" in action ? "Promote" : "Restore") : action;
    const label =
      typeof action === "object" && "promote" in action && action.promote === "release"
        ? "Deploy"
        : verb;
    const destructive = verb === "Stop" || verb === "Restore" || verb === "Promote";
    const target = { application, environment };
    ask(
      `${label} ${application.name} / ${environment.name}?`,
      `${revision}\n\n${effect[verb]}`,
      label,
      destructive,
      (client, current, key, signal) => submit(client, current, target, action, key, signal),
      ({ operation_id }) => {
        if (action === "Stop") toast(sample ? "Stopped services" : `Stopping ${environment.name}`);
        else if (action === "Start")
          toast(sample ? "Started services" : `Starting ${environment.name}`);
        else if (action === "Retry" && !sample) toast("Trying again");
        else deploymentLink(profile.id, application.id, environment.id, operation_id).onPress();
      },
      (simulation) => simulation.run(target, action),
    );
  }
  return { pending, sample, editable, confirm };
}

/** The next step after reading the failed indexer’s output in the sample. */
export function SampleRecovery(props: Props) {
  const { profile, application, environment } = props;
  const { confirm } = useDeploy(props);
  if (
    profile.origin !== undefined ||
    environment.id !== "app-search-production" ||
    environment.status?.state !== "failed"
  )
    return null;
  if (profile.simulation.writable(application)) {
    const revision = String(application.generation);
    return (
      <Section footer="The saved mount is writable. Deploy to replace the failed revision.">
        <Button
          primary
          title={`Deploy revision ${revision}`}
          onPress={() => {
            confirm("Deploy", `Saved revision ${revision}`);
          }}
        />
      </Section>
    );
  }
  return (
    <Row
      title="Edit volume mount"
      detail="Turn off Read-only so the indexer can write to /data."
      icon="externaldrive"
      onPress={() => {
        router.push({
          pathname: "/profiles/[profile]/applications/[application]/manifest",
          params: { profile: profile.id, application: application.id, item: "indexer/mounts/0" },
        });
      }}
    />
  );
}

/** What someone can do with an environment or preview, for its header menu. */
export function useEnvironmentActions(props: Props): {
  pending: boolean;
  actions: HeaderAction[];
} {
  const { profile, application, environment } = props;
  const { pending, editable, sample, confirm } = useDeploy(props);
  const preview = usePreviewActions(profile, props);
  if (environment.kind?.type === "preview") return preview;
  const revision = `Saved revision ${String(application.generation)}`;
  const { source } = environment;
  const stopped = environment.run_state === "stopped";
  const deployed = sample || (environment.latest_operation ?? undefined) !== undefined;
  const actions: HeaderAction[] = [];
  if (source.type === "promoted")
    actions.push({
      title: "Review promotion",
      icon: "arrow.up.circle",
      run: () => {
        reviewPromotion(profile.id, environment);
      },
    });
  else if (editable)
    actions.push({
      title: "Deploy",
      detail: revision,
      icon: "arrow.up.circle",
      run: () => {
        confirm(
          "Deploy",
          source.type === "branch"
            ? `${revision}\n${source.branch}, ${source.commit ?? "latest commit"}`
            : revision,
        );
      },
    });
  if (editable && deployed)
    actions.push({
      title: stopped ? "Start" : "Stop",
      icon: stopped ? "play.circle" : "stop.circle",
      destructive: !stopped,
      run: () => {
        confirm(stopped ? "Start" : "Stop", revision);
      },
    });
  return { pending, actions };
}

/** Retry the latest deployment when it failed, or restore an earlier one that succeeded. */
export function DeploymentControls(props: Props & { detail: Detail }) {
  const { environment, detail } = props;
  const { pending, editable, confirm } = useDeploy(props);
  if (environment.kind?.type === "preview") return <PreviewRestore {...props} />;
  if (!editable) return null;
  const { operation } = detail;
  const latest =
    props.profile.origin === undefined
      ? props.profile.simulation.deployments(environment)[0]?.operation
      : environment.latest_operation;
  const current = latest?.id === operation.id;
  const revision = `Revision ${String(operation.generation)}, ${dateTime(operation.created_at_ms)}\n${detail.release ?? operation.id}`;
  if (detail.succeeded === true && (!detail.current_target || !current))
    return (
      <Section>
        <Button
          title="Restore this deployment"
          destructive
          disabled={pending}
          onPress={() => {
            confirm({ restore: operation.id }, revision);
          }}
        />
      </Section>
    );
  if (
    current &&
    environment.run_state !== "stopped" &&
    operation.state === "failed" &&
    latest.attempt === operation.attempt
  )
    return (
      <Section>
        <Button
          primary
          title={pending ? "Retrying…" : "Retry"}
          disabled={pending}
          onPress={() => {
            confirm("Retry", revision);
          }}
        />
      </Section>
    );
  return null;
}

/** Deploy a release that was checked against its destination. */
export function PromotionControls(props: Props & { promotion: Promotion & { name: string } }) {
  const { promotion } = props;
  const { pending, editable, confirm } = useDeploy(props);
  if (!editable) return null;
  const release = promotion.promote === "release";
  return (
    <Section>
      <Button
        primary
        title={release ? "Deploy release" : `Promote from ${promotion.name}`}
        disabled={pending}
        onPress={() => {
          confirm(
            promotion,
            promotion.promote === "release"
              ? `Release ${promotion.release}`
              : `From ${promotion.name}, ${promotion.promote.deployment}\nRelease ${promotion.release}`,
          );
        }}
      />
    </Section>
  );
}

export function reviewPromotion(
  profile: string,
  environment: Target["environment"],
  release?: string,
) {
  router.push({
    pathname: "/profiles/[profile]/promotion",
    params: {
      profile,
      application: environment.application_id,
      environment: environment.id,
      ...(release === undefined ? {} : { release }),
    },
  });
}

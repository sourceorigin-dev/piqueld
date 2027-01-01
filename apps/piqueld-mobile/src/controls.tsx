import { PreviewRestore, usePreviewActions } from "./previews.tsx";
import { Alert } from "react-native";

import { useChange } from "./change.ts";
import { deploymentLink } from "./browse.tsx";
import type { Detail } from "./deployments.ts";
import { permitted, submit, type Target, type Action } from "./commands.ts";
import type { Action as HeaderAction } from "./header.tsx";
import { sampleDeployments } from "./sample.ts";
import type { ViewProfile } from "./profileScreen.tsx";
import { dateTime } from "./time.ts";
import { toast } from "./toast.tsx";
import { Button, Section } from "./ui.tsx";

const effect = {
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
  const { pending, identity, send, sample } = useChange(profile);
  const editable =
    !application.delete_intent &&
    !environment.delete_intent &&
    environment.kind?.type !== "preview" &&
    (sample || permitted(profile, application.id, "apps:deploy"));
  /** Ask, then act on the environment and follow what it starts. */
  function confirm(action: Action, revision: string) {
    const verb = typeof action === "object" ? "Restore" : action;
    const destructive = verb === "Stop" || verb === "Restore";
    Alert.alert(
      `${verb} ${application.name} / ${environment.name}?`,
      `${identity}\n${revision}\n\n${effect[verb]}`,
      sample
        ? [{ text: "Done" }]
        : [
            { text: "Cancel", style: "cancel" },
            {
              text: verb,
              style: destructive ? "destructive" : "default",
              onPress: () => {
                void send(
                  (client, current, key, signal) =>
                    submit(client, current, { application, environment }, action, key, signal),
                  ({ operation_id }) => {
                    if (action === "Stop") toast(`Stopping ${environment.name}`);
                    else if (action === "Start") toast(`Starting ${environment.name}`);
                    else if (action === "Retry") toast("Trying again");
                    else
                      deploymentLink(
                        profile.id,
                        application.id,
                        environment.id,
                        operation_id,
                      ).onPress();
                  },
                );
              },
            },
          ],
    );
  }
  return { pending, sample, editable, confirm };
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
  if (editable && source.type !== "promoted")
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
  const { pending, editable, sample, confirm } = useDeploy(props);
  if (environment.kind?.type === "preview") return <PreviewRestore {...props} />;
  if (!editable) return null;
  const { operation } = detail;
  const latest = sample
    ? sampleDeployments(environment)[0]?.operation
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

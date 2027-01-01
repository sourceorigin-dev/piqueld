import { uuid } from "expo";
import { useFocusEffect } from "expo-router";
import { useCallback, useRef, useState } from "react";
import { Alert } from "react-native";

import { deploymentLink } from "./browse.tsx";
import type { Detail } from "./deployments.ts";
import { canDeploy, submit, type Target, type Action, type Promotion } from "./commands.ts";
import { sampleDeployments } from "./sample.ts";
import { profiles, type ViewProfile } from "./profileScreen.tsx";
import { Button, Section } from "./ui.tsx";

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

export function Controls({
  profile,
  application,
  environment,
  detail,
  promotion,
}: Target & {
  promotion?: Promotion & { release: string; name: string };
  profile: ViewProfile;
  detail?: Detail;
}) {
  const [pending, setPending] = useState(false);
  const active = useRef<AbortController | null>(null);
  useFocusEffect(
    useCallback(
      () => () => {
        active.current?.abort();
        active.current = null;
        setPending(false);
      },
      [],
    ),
  );
  if (
    application.delete_intent ||
    environment.delete_intent ||
    environment.kind?.type === "preview" ||
    (profile.origin !== undefined && !canDeploy(profile, application.id))
  )
    return null;
  const sample = profile.origin === undefined;
  const latest = sample
    ? sampleDeployments(environment)[0]?.operation
    : environment.latest_operation;
  const stopped = environment.run_state === "stopped";
  const send = async (action: Action) => {
    if (profile.origin === undefined || active.current !== null) return;
    const controller = new AbortController();
    active.current = controller;
    setPending(true);
    try {
      const result = await profiles.change(profile, controller.signal, (client, current) =>
        submit(client, current, { application, environment }, action, uuid.v4(), controller.signal),
      );
      if (controller.signal.aborted) return;
      if (action === "Start" || action === "Stop") {
        Alert.alert(
          `${action} accepted`,
          `Check ${environment.name} and its services under Runtime. Operation ${result.operation_id}`,
        );
      } else if (detail?.operation.id === result.operation_id) {
        Alert.alert("Retry accepted", "Refresh to check the latest attempt.");
      } else
        deploymentLink(profile.id, application.id, environment.id, result.operation_id).onPress();
    } catch (error) {
      if (!controller.signal.aborted)
        Alert.alert(
          "Couldn’t confirm the change",
          error instanceof Error ? error.message : String(error),
        );
    } finally {
      if (active.current === controller) {
        active.current = null;
        setPending(false);
      }
    }
  };

  const identity = sample
    ? "Sample only. No changes will be sent."
    : `${profile.name}
${profile.account.username} on ${profile.origin}`;
  function button(action: Action, title: string, revision: string) {
    const verb =
      typeof action === "object" ? ("promote" in action ? "Promote" : "Restore") : action;
    const destructive = verb === "Stop" || verb === "Restore" || verb === "Promote";
    return (
      <Button
        title={title}
        destructive={destructive}
        disabled={pending}
        onPress={() => {
          Alert.alert(
            `${verb} ${application.name} / ${environment.name}?`,
            `${identity}
${revision}

${effect[verb]}`,
            sample
              ? [{ text: "Done" }]
              : [
                  { text: "Cancel", style: "cancel" },
                  {
                    text: verb,
                    style: destructive ? "destructive" : "default",
                    onPress: () => {
                      void send(action);
                    },
                  },
                ],
          );
        }}
      />
    );
  }
  if (promotion !== undefined)
    return (
      <Section>
        {button(
          promotion,
          `Promote from ${promotion.name}`,
          `Source ${promotion.name} • ${promotion.promote}\nRelease ${promotion.release}`,
        )}
      </Section>
    );
  if (detail !== undefined) {
    const { operation } = detail;
    const selected = `Revision ${String(operation.generation)} • ${new Date(operation.created_at_ms).toLocaleString()}
${detail.release ?? operation.id}`;
    const current = latest?.id === operation.id;
    if (detail.succeeded === true && (!detail.current_target || !current)) {
      return (
        <Section>{button({ restore: operation.id }, "Restore this deployment", selected)}</Section>
      );
    }
    if (
      !stopped &&
      current &&
      operation.state === "failed" &&
      latest.attempt === operation.attempt
    ) {
      return <Section>{button("Retry", "Retry latest deployment", selected)}</Section>;
    }
    return null;
  }
  const revision = `Saved revision ${String(application.generation)}`;
  const source = environment.source;
  const deployed = latest !== null && latest !== undefined;
  if (!deployed && source.type === "promoted") return null;
  return (
    <Section title="Actions">
      {source.type === "promoted"
        ? null
        : button(
            "Deploy",
            "Deploy saved revision",
            source.type === "branch"
              ? `${revision}
${source.branch} • ${source.commit ?? "latest commit"}`
              : revision,
          )}
      {deployed
        ? button(
            stopped ? "Start" : "Stop",
            stopped ? "Start environment" : "Stop environment",
            revision,
          )
        : null}
    </Section>
  );
}

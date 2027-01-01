import { PreviewControls } from "./previews.tsx";
import { router } from "expo-router";
import { ActionSheetIOS, Alert } from "react-native";

import { useChange } from "./change.ts";
import { deploymentLink } from "./browse.tsx";
import type { Detail } from "./deployments.ts";
import { permitted, submit, type Target, type Action, type Promotion } from "./commands.ts";
import { sampleDeployments } from "./sample.ts";
import type { ViewProfile } from "./profileScreen.tsx";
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

export function Controls({
  profile,
  application,
  environment,
  detail,
  promotion,
}: Target & {
  promotion?: Promotion & { name: string };
  profile: ViewProfile;
  detail?: Detail;
}) {
  const { pending, identity, send: change, sample } = useChange(profile);
  if (environment.kind?.type === "preview")
    return (
      <PreviewControls
        profile={profile}
        application={application}
        environment={environment}
        {...(detail === undefined ? {} : { detail })}
      />
    );
  const editable =
    !application.delete_intent &&
    !environment.delete_intent &&
    (profile.origin === undefined || permitted(profile, application.id, "apps:deploy"));
  if (!editable && (detail !== undefined || promotion !== undefined)) return null;
  const latest = sample
    ? sampleDeployments(environment)[0]?.operation
    : environment.latest_operation;
  const stopped = environment.run_state === "stopped";
  const send = (action: Action) =>
    change(
      (client, current, key, signal) =>
        submit(client, current, { application, environment }, action, key, signal),
      (result) => {
        if (action === "Start" || action === "Stop") {
          Alert.alert(
            `${action} accepted`,
            `Check ${environment.name} and its services under Runtime. Operation ${result.operation_id}`,
          );
        } else if (detail?.operation.id === result.operation_id) {
          Alert.alert("Retry accepted", "Refresh to check the latest attempt.");
        } else
          deploymentLink(profile.id, application.id, environment.id, result.operation_id).onPress();
      },
    );
  function confirm(action: Action, revision: string) {
    const verb =
      typeof action === "object" ? ("promote" in action ? "Promote" : "Restore") : action;
    const label =
      typeof action === "object" && "promote" in action && action.promote === "release"
        ? "Deploy"
        : verb;
    const destructive = verb === "Stop" || verb === "Restore" || verb === "Promote";
    Alert.alert(
      `${label} ${application.name} / ${environment.name}?`,
      `${identity}
${revision}

${effect[verb]}`,
      sample
        ? [{ text: "Done" }]
        : [
            { text: "Cancel", style: "cancel" },
            {
              text: label,
              style: destructive ? "destructive" : "default",
              onPress: () => {
                void send(action);
              },
            },
          ],
    );
  }
  function button(action: Action, title: string, revision: string) {
    return (
      <Button
        title={title}
        destructive={typeof action === "object"}
        disabled={pending}
        onPress={() => {
          confirm(action, revision);
        }}
      />
    );
  }
  if (promotion !== undefined)
    return (
      <Section>
        {button(
          promotion,
          promotion.promote === "release" ? "Deploy release" : `Promote from ${promotion.name}`,
          promotion.promote === "release"
            ? `Release ID • ${promotion.release}`
            : `Source ${promotion.name} • ${promotion.promote.deployment}\nRelease ID • ${promotion.release}`,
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
  const manifest = {
    title: "View saved manifest",
    run: () => {
      router.push({
        pathname: "/profiles/[profile]/applications/[application]",
        params: { profile: profile.id, application: application.id, view: "manifest" },
      });
    },
  };
  const actions = [manifest];
  if (source.type === "promoted") {
    actions.push({
      title: "Review promotion",
      run: () => {
        reviewPromotion(profile.id, environment);
      },
    });
  } else if (editable) {
    actions.push({
      title: "Deploy saved revision",
      run: () => {
        confirm(
          "Deploy",
          source.type === "branch"
            ? `${revision}
${source.branch} • ${source.commit ?? "latest commit"}`
            : revision,
        );
      },
    });
  }
  const canToggle = editable && latest !== null && latest !== undefined;
  if (canToggle)
    actions.push({
      title: stopped ? "Start environment" : "Stop environment",
      run: () => {
        confirm(stopped ? "Start" : "Stop", revision);
      },
    });
  const direct = actions.length === 1;
  const open = () => {
    ActionSheetIOS.showActionSheetWithOptions(
      {
        title: `${application.name} / ${environment.name}`,
        message: revision,
        options: [...actions.map((item) => item.title), "Cancel"],
        cancelButtonIndex: actions.length,
        ...(canToggle && !stopped ? { destructiveButtonIndex: actions.length - 1 } : {}),
      },
      (index) => {
        actions[index]?.run();
      },
    );
  };
  return (
    <Section>
      <Row
        title={direct ? manifest.title : "Environment actions"}
        icon={direct ? "doc.text" : "ellipsis.circle"}
        value={`Revision ${String(application.generation)}`}
        busy={pending}
        hint={
          direct
            ? "Shows the application’s saved configuration"
            : "Shows actions for this environment and the saved manifest"
        }
        {...(pending ? {} : { onPress: direct ? manifest.run : open })}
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

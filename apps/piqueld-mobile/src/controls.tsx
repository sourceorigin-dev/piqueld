import { uuid } from "expo";
import { useFocusEffect } from "expo-router";
import { useCallback, useRef, useState } from "react";
import { Alert } from "react-native";

import { canDeploy, submit, type Target, type Action } from "./commands.ts";
import { profiles, type ViewProfile } from "./profileScreen.tsx";
import { Button, Section } from "./ui.tsx";

const effect: Record<Action, string> = {
  Stop: "Withdraw routes and scale services to zero. Configuration, volumes and secrets stay in place. Automatic deployments pause.",
  Start:
    "Restore replicas and routes. The latest operation can run again, including jobs. Deploying on push can pick up missed commits.",
};

export function Controls({ profile, application, environment }: Target & { profile: ViewProfile }) {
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
    (profile.origin !== undefined &&
      (!canDeploy(profile, application.id) ||
        environment.latest_operation === undefined ||
        environment.latest_operation === null))
  )
    return null;
  const action = environment.run_state === "stopped" ? "Start" : "Stop";
  const send = async () => {
    if (profile.origin === undefined || active.current !== null) return;
    const controller = new AbortController();
    active.current = controller;
    setPending(true);
    try {
      const result = await profiles.change(profile, controller.signal, (client, current) =>
        submit(client, current, { application, environment }, action, uuid.v4(), controller.signal),
      );
      if (!controller.signal.aborted)
        Alert.alert(
          `${action} accepted`,
          `Check ${environment.name} and its services under Runtime. Operation ${result.operation_id}`,
        );
    } catch (error) {
      if (!controller.signal.aborted)
        Alert.alert(
          `Couldn’t confirm ${action.toLowerCase()}`,
          error instanceof Error ? error.message : String(error),
        );
    } finally {
      if (active.current === controller) {
        active.current = null;
        setPending(false);
      }
    }
  };
  const sample = profile.origin === undefined;
  const identity = sample
    ? "Sample only. No changes will be sent."
    : `${profile.name}\n${profile.account.username} on ${profile.origin}`;
  return (
    <Section>
      <Button
        title={`${action} environment`}
        destructive={action === "Stop"}
        disabled={pending}
        onPress={() => {
          Alert.alert(
            `${action} ${application.name} / ${environment.name}?`,
            `${identity}\nSaved revision ${String(application.generation)}\n\n${effect[action]}`,
            sample
              ? [{ text: "Done" }]
              : [
                  { text: "Cancel", style: "cancel" },
                  {
                    text: action,
                    style: action === "Stop" ? "destructive" : "default",
                    onPress: () => {
                      void send();
                    },
                  },
                ],
          );
        }}
      />
    </Section>
  );
}

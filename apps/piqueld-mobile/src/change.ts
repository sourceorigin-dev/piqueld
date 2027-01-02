import type { Simulation } from "./simulation.ts";
import type { Profile } from "./profiles.ts";
import type { Client } from "@piqueld/client";
import { uuid } from "expo";
import { router, useFocusEffect } from "expo-router";
import { useCallback, useRef, useState } from "react";
import { Alert } from "react-native";

import { useDraft } from "./drafts.tsx";
import { profiles, type ViewProfile } from "./profileScreen.tsx";
import { ConfirmationRequired, type Installation } from "./session.ts";
import { toast } from "./toast.tsx";
import { reportFailure } from "./ui.tsx";

export interface Confirmation {
  title: string;
  message: string;
  verb: string;
  accept: () => void;
}

export function useChange(profile: Profile | ViewProfile, changed = false) {
  const draft = useDraft(changed);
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
  const submit = async <T>(
    request: (
      client: Client,
      current: Installation,
      key: string,
      signal: AbortSignal,
    ) => Promise<T>,
    accepted: (result: T) => void,
    simulate?: (simulation: Simulation) => T,
  ) => {
    if (active.current !== null) return;
    if (profile.origin === undefined) {
      if (simulate === undefined) toast("Sample only. No changes were sent.", "muted");
      else accepted(simulate(profile.simulation));
      return;
    }
    const controller = new AbortController();
    active.current = controller;
    if (changed) draft.report?.(undefined);
    setPending(true);
    try {
      const result = await profiles.change(profile, controller.signal, (client, current) =>
        request(client, current, uuid.v4(), controller.signal),
      );
      if (!controller.signal.aborted) accepted(result);
    } catch (error) {
      if (controller.signal.aborted) return;
      if (error instanceof ConfirmationRequired) {
        Alert.alert(
          "Confirm with your passkey",
          "Your dashboard opens to confirm it’s you. Your draft stays here: save it again when you return.",
          [
            { text: "Cancel", style: "cancel" },
            {
              text: "Continue",
              onPress: () => {
                router.push({
                  pathname: "/add-profile",
                  params: { reauth: profile.id, action: error.action },
                });
              },
            },
          ],
        );
      } else {
        const message = error instanceof Error ? error.message : String(error);
        if (changed) draft.report?.(message);
        Alert.alert("Couldn’t confirm the change", message);
      }
    } finally {
      if (active.current === controller) {
        active.current = null;
        setPending(false);
      }
    }
  };

  function send<T>(...args: Parameters<typeof submit<T>>) {
    submit(...args).catch(reportFailure);
  }

  const sample = profile.origin === undefined;
  const identity = sample
    ? "Sample only. No changes will be sent."
    : `${profile.account.username} on ${profile.name}`;
  /** Ask before sending a change, then report it with a toast or hand its result on. */
  function confirm<T>(
    title: string,
    message: string,
    verb: string,
    destructive: boolean,
    request: Parameters<typeof send<T>>[0],
    accepted: string | ((result: T) => void),
    simulate?: (simulation: Simulation) => T,
    present?: (review: Confirmation) => void,
  ) {
    const detail = `${message}\n\n${identity}`;
    if (sample && simulate === undefined) {
      Alert.alert(title, detail, [{ text: "Done" }]);
      return;
    }
    function accept() {
      send(
        request,
        (result) => {
          if (changed) draft.saved();
          if (typeof accepted === "string") toast(accepted);
          else accepted(result);
        },
        simulate,
      );
    }
    if (present !== undefined) present({ title, message: detail, verb, accept });
    else
      Alert.alert(title, detail, [
        { text: "Cancel", style: "cancel" },
        { text: verb, style: destructive ? "destructive" : "default", onPress: accept },
      ]);
  }
  return { identity, pending, send, sample, confirm };
}

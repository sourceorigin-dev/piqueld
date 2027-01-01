import type { Client } from "@piqueld/client";
import { uuid } from "expo";
import { useFocusEffect } from "expo-router";
import { useCallback, useRef, useState } from "react";
import { Alert } from "react-native";

import { profiles, type ViewProfile } from "./profileScreen.tsx";
import type { Installation } from "./session.ts";

export function useChange(profile: ViewProfile) {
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
  const send = async <T>(
    request: (
      client: Client,
      current: Installation,
      key: string,
      signal: AbortSignal,
    ) => Promise<T>,
    accepted: (result: T) => void,
  ) => {
    if (profile.origin === undefined || active.current !== null) return;
    const controller = new AbortController();
    active.current = controller;
    setPending(true);
    try {
      const result = await profiles.change(profile, controller.signal, (client, current) =>
        request(client, current, uuid.v4(), controller.signal),
      );
      if (!controller.signal.aborted) accepted(result);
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

  const sample = profile.origin === undefined;
  const identity = sample
    ? "Sample only. No changes will be sent."
    : `${profile.name}
${profile.account.username} on ${profile.origin}`;
  return { identity, pending, send, sample };
}

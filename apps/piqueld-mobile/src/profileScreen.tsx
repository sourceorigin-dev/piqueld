import { useQuery } from "@tanstack/react-query";
import { router, useIsFocused, useLocalSearchParams } from "expo-router";
import * as SecureStore from "expo-secure-store";
import {
  Activity,
  useState,
  useSyncExternalStore,
  type ComponentType,
  type ReactNode,
} from "react";
import { ActionSheetIOS, Alert, AppState, RefreshControl } from "react-native";

import { Profiles, type Profile } from "./profiles.ts";
import { sample } from "./sample.ts";
import type { Installation } from "./session.ts";
import { Account, Button, MissingProfile, Row, Screen, Section } from "./ui.tsx";

export const profiles = new Profiles({
  getItem: SecureStore.getItem,
  setItem: (key, value) => {
    SecureStore.setItem(key, value, {
      keychainAccessible: SecureStore.WHEN_UNLOCKED_THIS_DEVICE_ONLY,
    });
  },
});

profiles.onUnconfirmed = ({ origin, account }) => {
  Alert.alert(
    "Sign-out unconfirmed",
    `The previous login for ${account.username} on ${origin} may still work. Revoke that piqueld-mobile session under Administration → Accounts from another login.`,
  );
};

function subscribe(listener: () => void) {
  const subscription = AppState.addEventListener("change", listener);
  return () => {
    subscription.remove();
  };
}

export function useProfileVisible() {
  const active = useSyncExternalStore(subscribe, () => AppState.currentState === "active");
  return useIsFocused() && active;
}

export function useProfiles() {
  return useSyncExternalStore(profiles.subscribe, profiles.list);
}

export function refresh(id: string) {
  return profiles.queries.invalidateQueries({ queryKey: [id] });
}

export function changeProfile(change: () => void): void {
  try {
    change();
  } catch {
    Alert.alert("Couldn’t update profiles", "Unlock this iPhone and try again.");
  }
}

function manage(profile: Profile): void {
  const remove = "Remove profile";
  const signOut = "Sign out";
  const options = ["Rename", ...(profile.signedIn ? [signOut] : []), remove, "Cancel"];
  const identity = `${profile.account.username} on ${profile.origin}`;
  ActionSheetIOS.showActionSheetWithOptions(
    {
      title: profile.name,
      message: identity,
      options,
      cancelButtonIndex: options.length - 1,
      destructiveButtonIndex: options.indexOf(remove),
    },
    (index) => {
      const action = options[index];
      if (action === "Rename") {
        Alert.prompt(
          "Rename profile",
          profile.origin,
          [
            { text: "Cancel", style: "cancel" },
            {
              text: "Save",
              onPress: (name) => {
                if (name !== undefined)
                  changeProfile(() => {
                    profiles.rename(profile, name);
                  });
              },
            },
          ],
          "plain-text",
          profile.name,
        );
      } else if (action === remove || action === signOut) {
        const effect =
          action === remove
            ? "Remove this profile from this iPhone."
            : "Keep this profile so you can sign in again.";
        const warning = profile.signedIn
          ? " If the daemon is offline, the session may remain valid there."
          : "";
        Alert.alert(`${action}?`, `${identity}\n${effect}${warning}`, [
          { text: "Cancel", style: "cancel" },
          {
            text: action,
            style: "destructive",
            onPress: () => {
              changeProfile(() => {
                profiles.end(profile, action === remove);
                router.dismissTo("/");
              });
            },
          },
        ]);
      }
    },
  );
}

export type ViewProfile = Installation &
  (Profile | (Pick<Profile, "id" | "name"> & { origin?: never }));
type Content = ComponentType<{ profile: ViewProfile }>;

/** Keep the account and daemon visible even when the profile can't load. */
export function ProfileScreen({
  content: Content,
  live: Live,
}: {
  content: Content;
  live?: ComponentType<{ profile: Profile; children: ReactNode }>;
}) {
  const { profile: id } = useLocalSearchParams<{ profile: string }>();
  const current = useProfiles()?.[0];
  const visible = useProfileVisible();
  const [pulling, setPulling] = useState(false);
  if (id === sample.id)
    return (
      <Screen>
        <Content profile={sample} />
      </Screen>
    );
  if (current?.id !== id) return <MissingProfile />;
  const account = (
    <Account
      username={current.account.username}
      origin={current.origin}
      onPress={() => {
        manage(current);
      }}
    />
  );
  if (current.signedIn && Live !== undefined)
    return (
      <Live key={`${id}-${String(current.generation)}`} profile={current}>
        {account}
      </Live>
    );
  return (
    <Screen
      refreshControl={
        current.signedIn ? (
          <RefreshControl
            refreshing={pulling}
            onRefresh={() => {
              if (!visible || pulling) return;
              setPulling(true);
              void refresh(current.id).finally(() => {
                setPulling(false);
              });
            }}
          />
        ) : undefined
      }
    >
      {account}
      {current.signedIn ? (
        <Connected
          key={`${id}-${String(current.generation)}`}
          profile={current}
          content={Content}
        />
      ) : (
        <Section footer="This profile is signed out. Sessions expire after 30 days and can be revoked under Administration → Accounts.">
          <Button
            title="Sign in again"
            onPress={() => {
              router.replace({ pathname: "/add-profile", params: { reauth: id } });
            }}
          />
        </Section>
      )}
    </Screen>
  );
}

function Connected({ profile, content: Content }: { profile: Profile; content: Content }) {
  const visible = useProfileVisible();
  const { application, environment } = useLocalSearchParams<{
    application?: string;
    environment?: string;
  }>();
  const selection =
    application !== undefined && environment !== undefined
      ? { application, environment }
      : undefined;
  const query = useQuery(
    { ...profiles.query(profile, selection), subscribed: visible },
    profiles.queries,
  );
  const show = visible && query.isSuccess && query.isFetchedAfterMount && !query.isFetching;
  return (
    <>
      {query.isError && !query.isFetching ? (
        <Section footer={query.error.message}>
          <Button
            title="Try again"
            onPress={() => {
              void query.refetch();
            }}
          />
        </Section>
      ) : show ? null : (
        <Section>
          <Row title="Reading the daemon" busy />
        </Section>
      )}
      <Activity mode={show ? "visible" : "hidden"}>
        <Content profile={{ ...profile, ...(query.data ?? { applications: [] }) }} />
      </Activity>
    </>
  );
}

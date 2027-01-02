import {
  QueryClientProvider,
  skipToken,
  useQuery,
  type UseQueryOptions,
} from "@tanstack/react-query";
import { router, useIsFocused, usePathname } from "expo-router";
import * as SecureStore from "expo-secure-store";
import {
  createContext,
  use,
  useEffect,
  useLayoutEffect,
  useRef,
  useReducer,
  useState,
  useSyncExternalStore,
  type ComponentType,
  type ReactNode,
} from "react";
import { Alert, RefreshControl } from "react-native";

import { useUnlocked } from "./appLock.ts";
import { DraftScreen, ProfileDrafts } from "./drafts.tsx";
import { running } from "./deploymentStatus.ts";
import { activeRun, runTitle, runTone, updates } from "./maintenance.ts";
import { Profiles, type Profile } from "./profiles.ts";
import { Simulation } from "./simulation.ts";
import { sample } from "./sample.ts";
import type { Installation } from "./session.ts";
import { clock } from "./time.ts";
import { toast } from "./toast.tsx";
import {
  reportFailure,
  Button,
  Empty,
  Failed,
  Loading,
  MissingProfile,
  Row,
  Screen,
  Section,
} from "./ui.tsx";

export const profiles = new Profiles({
  getItem: SecureStore.getItem,
  setItem: (key, value) => {
    SecureStore.setItem(key, value, {
      keychainAccessible: SecureStore.WHEN_UNLOCKED_THIS_DEVICE_ONLY,
    });
  },
});

profiles.onRefreshError = reportFailure;
profiles.onUnconfirmed = ({ origin, account }) => {
  Alert.alert(
    "Sign-out unconfirmed",
    `The previous login for ${account.username} on ${origin} may still work, and its alerts may still arrive. Revoke that piqueld-mobile session under Administration → Accounts from another login.`,
  );
};

/** Whether this screen is in front in the foreground, for connections that must end when it isn't. */
export function useProfileVisible() {
  const active = useUnlocked();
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

/** Ask for a new local name for `profile`. */
export function renameProfile(profile: Profile): void {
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
}

/** Confirm, then sign out of `profile`, and forget it on this device when `remove`. */
export function endProfile(profile: Profile, remove: boolean): void {
  const action = remove ? "Remove profile" : "Sign out";
  const effect = remove
    ? "Remove this profile from this device."
    : "Keep this profile so you can sign in again.";
  const warning = profile.signedIn
    ? " Unsaved edits on all tabs will be lost. If the daemon is offline, the session may remain valid there."
    : "";
  Alert.alert(
    `${action}?`,
    `${profile.account.username} on ${profile.origin}\n${effect}${warning}`,
    [
      { text: "Cancel", style: "cancel" },
      {
        text: action,
        style: "destructive",
        onPress: () => {
          changeProfile(() => {
            profiles.end(profile, remove);
            if (remove) router.dismissTo("/profiles");
          });
        },
      },
    ],
  );
}

export type ViewProfile = Installation &
  (Profile | (Pick<Profile, "id" | "name" | "pins"> & { origin?: never; simulation: Simulation }));

/** Toggle an environment shortcut within this profile only. */
export function togglePin(profile: ViewProfile, environment: string) {
  if (profile.origin === undefined) profile.simulation.pin(environment);
  else
    changeProfile(() => {
      profiles.togglePin(profile, environment);
    });
}

/** The open profile: what it can see, once read, and how the last read went. */
interface Open {
  /** The signed-in profile, or nothing for the sample installation. */
  login?: Profile;
  reset?: () => void;
  view?: ViewProfile;
  problem?: { message: string; since?: number; retrying: boolean; retry: () => void };
  /** The update in progress. It restarts the daemon, so failed reads are expected until it stalls. */
  update?: { stalled: boolean };
}

const Current = createContext<Open>({});

/** The open profile, for the headers and screens under `ProfileProvider`. */
export function useOpenProfile(): Open {
  return use(Current);
}

/** Open the profile `id` for the screens inside, or say why it can’t be. */
export function ProfileProvider({ id, children }: { id: string; children: ReactNode }) {
  if (id === sample.id) return <SampleProvider>{children}</SampleProvider>;
  return <SavedProvider id={id}>{children}</SavedProvider>;
}

function SampleProvider({ children }: { children: ReactNode }) {
  useLayoutEffect(() => profiles.enterSample(), []);
  const [reset, restart] = useReducer((key: number) => key + 1, 0);
  return (
    <Visit key={reset} reset={restart}>
      {children}
    </Visit>
  );
}

function Visit({ children, reset }: { children: ReactNode; reset: () => void }) {
  const [, redraw] = useReducer((key: number) => key + 1, 0);
  const [simulation] = useState(() => new Simulation(redraw));
  const view = {
    id: sample.id,
    name: sample.name,
    applications: simulation.applications,
    pins: simulation.pins,
    simulation,
  };
  return (
    <Current value={{ view, reset }}>
      <ProfileDrafts>{children}</ProfileDrafts>
    </Current>
  );
}

function SavedProvider({ id, children }: { id: string; children: ReactNode }) {
  const current = useProfiles()?.[0];
  const tabs = <ProfileDrafts>{children}</ProfileDrafts>;
  if (current?.id !== id) return <MissingProfile />;
  if (!current.signedIn) return <SignedOut profile={current} />;
  return (
    <QueryClientProvider client={profiles.queries}>
      <Connected key={`${id}-${String(current.generation)}`} profile={current}>
        {tabs}
      </Connected>
    </QueryClientProvider>
  );
}

function SignedOut({ profile }: { profile: Profile }) {
  return (
    <Screen>
      <Empty
        icon="lock"
        title={`Signed out of ${profile.name}`}
        detail={`Sessions expire after 30 days, and can be revoked from the dashboard. Sign in as ${profile.account.username} to continue.`}
      />
      <Section>
        <Button
          primary
          title="Sign in again"
          onPress={() => {
            router.push({ pathname: "/add-profile", params: { reauth: profile.id } });
          }}
        />
      </Section>
      <Section>
        <Button
          title="All profiles"
          onPress={() => {
            router.dismissTo("/profiles");
          }}
        />
        <Button
          title="Remove profile"
          destructive
          onPress={() => {
            endProfile(profile, true);
          }}
        />
      </Section>
    </Screen>
  );
}

/** How often to read the installation: faster while something is changing. */
function interval({ applications }: Installation) {
  return applications.some((app) => app.environments.some((env) => running(env).tone === "pending"))
    ? 4000
    : 30_000;
}

/** How often to ask about an update in progress, in milliseconds. */
const UPDATING_MS = 3000;
/** How long the daemon can stay silent during an update before something is wrong. */
const STALLED_MS = 120_000;

/** Follow the update that the last read of `updates` found in progress, and say how it ended. */
function useUpdateRun(profile: Profile) {
  const { data, dataUpdatedAt, errorUpdatedAt } = useQuery(
    {
      ...profiles.read(profile, "updates", updates),
      enabled: ({ state }) => activeRun(state.data) !== undefined,
      refetchInterval: UPDATING_MS,
    },
    profiles.queries,
  );
  const active = activeRun(data);
  const followed = useRef<number>(undefined);
  const run = data?.run;
  useEffect(() => {
    if (active !== undefined) followed.current = active.started_at_ms;
    else if (run !== undefined && run !== null && followed.current === run.started_at_ms) {
      followed.current = undefined;
      toast(runTitle(run), runTone(run));
      refresh(profile.id).catch(reportFailure);
    }
  }, [active, run, profile.id]);
  return active === undefined
    ? undefined
    : { stalled: errorUpdatedAt - dataUpdatedAt > STALLED_MS };
}

function Connected({ profile, children }: { profile: Profile; children: ReactNode }) {
  const update = useUpdateRun(profile);
  const { data, error, dataUpdatedAt, isFetching } = useQuery(
    {
      ...profiles.query(profile),
      refetchInterval: ({ state }) =>
        update !== undefined
          ? UPDATING_MS
          : state.data === undefined
            ? false
            : interval(state.data),
    },
    profiles.queries,
  );
  return (
    <Current
      value={{
        login: profile,
        ...(update === undefined ? {} : { update }),
        ...(data === undefined ? {} : { view: { ...profile, ...data } }),
        ...(error === null
          ? {}
          : {
              problem: {
                message: error.message,
                ...(data === undefined ? {} : { since: dataUpdatedAt }),
                retrying: isFetching,
                retry: () => {
                  refresh(profile.id).catch(reportFailure);
                },
              },
            }),
      }}
    >
      {children}
    </Current>
  );
}

/**
 * Read with the signed-in profile’s session while this screen is in front.
 * The sample installation never sends a request, and gets no data.
 */
export function useLive<T>(
  profile: Profile | { id: string; origin?: never },
  options: (profile: Profile) => UseQueryOptions<T>,
) {
  const focused = useIsFocused();
  return useQuery<T>(
    profile.origin === undefined
      ? { queryKey: [profile.id], queryFn: skipToken }
      : { subscribed: focused, ...options(profile) },
    profiles.queries,
  );
}

/** Pulling down reads everything on screen again, unless the profile is the sample. */
export function useRefreshControl() {
  const { login } = useOpenProfile();
  const [pulling, setPulling] = useState(false);
  if (login === undefined) return undefined;
  return (
    <RefreshControl
      refreshing={pulling}
      onRefresh={() => {
        if (pulling) return;
        setPulling(true);
        refresh(login.id)
          .finally(() => {
            setPulling(false);
          })
          .catch(reportFailure);
      }}
    />
  );
}

/**
 * Why the last read failed and since when the data is old, with a way to try
 * again. During an update it says that the daemon is restarting instead.
 */
export function Problem() {
  const { login, problem, update } = useOpenProfile();
  const pathname = usePathname();
  if (problem === undefined) return null;
  if (update !== undefined && pathname.endsWith("/updates")) return null;
  if (login !== undefined && update?.stalled === false)
    return (
      <Section>
        <Row
          title="piqueld is restarting"
          detail="An update is being installed. This screen catches up by itself."
          busy
          onPress={() => {
            router.push({ pathname: "/profiles/[profile]/updates", params: { profile: login.id } });
          }}
        />
      </Section>
    );
  const { message, since, retrying, retry } = problem;
  return (
    <Failed
      title={since === undefined ? "Couldn’t open this profile" : "Couldn’t refresh"}
      message={since === undefined ? message : `${message} Showing data from ${clock(since)}.`}
      reading={retrying}
      retry={retry}
    />
  );
}

/** Why `label` couldn’t be read, unless `Problem` already says so or an update is restarting the daemon. */
export function ReadFailed({
  label,
  error,
  reading,
  retry,
}: {
  label: string;
  error: Error;
  reading: boolean;
  retry: () => void;
}) {
  const { problem, update } = useOpenProfile();
  if (update?.stalled === false) return <Loading label={label} />;
  if (problem?.message === error.message) return null;
  return (
    <Failed
      title={`Couldn’t read ${label}`}
      message={error.message}
      reading={reading}
      retry={retry}
    />
  );
}

/**
 * A screen of the open profile, with its loading and failed states. The
 * content scrolls, unless it is `bare` and brings its own list.
 */
export function ProfileFrame({
  children,
  bare = false,
}: {
  children: (profile: ViewProfile) => ReactNode;
  bare?: boolean;
}) {
  const { view, problem } = useOpenProfile();
  const refreshControl = useRefreshControl();
  if (bare && view !== undefined) return children(view);
  return (
    <Screen refreshControl={refreshControl}>
      <Problem />
      {view === undefined
        ? problem === undefined && <Loading label="installation" />
        : children(view)}
    </Screen>
  );
}

/** `ProfileFrame` around one component that takes the profile. */
export function ProfileScreen({
  content: Content,
  bare = false,
}: {
  content: ComponentType<{ profile: ViewProfile }>;
  bare?: boolean;
}) {
  return (
    <ProfileFrame bare={bare}>
      {(profile) => (
        <DraftScreen>
          <Content profile={profile} />
        </DraftScreen>
      )}
    </ProfileFrame>
  );
}

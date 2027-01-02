import type { Simulation } from "./simulation.ts";
import type { Client, Schemas } from "@piqueld/client";
import { router, useLocalSearchParams, usePathname } from "expo-router";
import type { ReactNode } from "react";
import { Keyboard } from "react-native";

import {
  profiles,
  ReadFailed,
  useLive,
  useOpenProfile,
  type ViewProfile,
} from "./profileScreen.tsx";
import { useEditing, useOriginal } from "./drafts.tsx";
import { samplePreviews } from "./sample.ts";
import { PermissionDenied, ResourceUnavailable, Unreachable } from "./session.ts";
import { reportFailure, Loading, Row, Section } from "./ui.tsx";

/** Open the same screen from an overview row or the application list. */
export function deploymentLink(
  profile: string,
  application: string,
  environment: string,
  deployment?: string,
) {
  const params = { profile, application, environment };
  return {
    hint:
      deployment === undefined
        ? "Shows recent deployments"
        : "Shows the deployment result and steps",
    onPress: () => {
      Keyboard.dismiss();
      if (deployment === undefined) {
        router.push({
          pathname: "/profiles/[profile]/applications/[application]/[environment]",
          params,
        });
      } else {
        router.push({
          pathname: "/profiles/[profile]/applications/[application]/[environment]/[deployment]",
          params: { ...params, deployment },
        });
      }
    },
  };
}

/** Rows to what happened in one environment: its events, builds and analytics. */
export function ActivityLinks({
  id,
  environment,
}: {
  id: string;
  environment: Schemas["EnvironmentSummary"];
}) {
  const params = {
    profile: id,
    application: environment.application_id,
    environment: environment.id,
  };
  return (
    <>
      <Row
        title="Events"
        icon="clock.arrow.circlepath"
        onPress={() => {
          router.push({ pathname: "/profiles/[profile]/events", params });
        }}
      />
      <Row
        title="Builds and jobs"
        icon="hammer"
        onPress={() => {
          router.push({ pathname: "/profiles/[profile]/builds", params });
        }}
      />
      <Row
        title="Deployment analytics"
        icon="chart.bar"
        onPress={() => {
          router.push({ pathname: "/profiles/[profile]/analytics", params });
        }}
      />
    </>
  );
}

/** The item that stands for one that doesn’t exist yet. No name or ID contains it. */
export const NEW = "@new";

/**
 * Which item of its list this screen is open on, or nothing for the list
 * itself. `open` shows another item, or a form for a `NEW` one, on top.
 */
export function useItem() {
  const params = useLocalSearchParams<{ item?: string }>();
  const pathname = usePathname();
  return {
    item: params.item,
    open: (item: string) => {
      router.push({ pathname, params: { ...params, item } });
    },
  };
}

/** Resolve the route's IDs within this login's applications, reading a preview when needed. */
export function useSelection(profile: ViewProfile) {
  const params = useLocalSearchParams<{
    application: string;
    environment?: string;
    deployment: string;
  }>();
  const application = profile.applications.find((app) => app.id === params.application);
  const listed = application?.environments.find(
    (env) => env.id === params.environment && env.application_id === application.id,
  );
  const missing = params.environment !== undefined && listed === undefined;
  const live = profile.origin !== undefined && application !== undefined && missing;
  const preview = useLive(profile, (login) => ({
    ...profiles.preview(login, {
      application: params.application,
      environment: params.environment ?? "",
    }),
    enabled: live,
  }));
  const sample =
    profile.origin === undefined && missing
      ? samplePreviews.find(
          ({ preview }) =>
            preview.id === params.environment && preview.application_id === application?.id,
        )
      : undefined;
  const environment =
    listed ??
    (sample === undefined
      ? live
        ? (preview.data ?? undefined)
        : undefined
      : { ...sample.preview, status: sample.status });
  return {
    application,
    environment,
    deployment: params.deployment,
    pending: live && preview.isPending,
  };
}

/** What a screen shows when its item was removed or hidden. */
export function Unavailable() {
  return (
    <Section>
      <Row
        title="No longer available"
        detail="Go back and choose another item. It may have been removed or your access may have changed."
      />
    </Section>
  );
}

interface Resource<T> {
  profile: ViewProfile;
  resource: string;
  /** How long until the next read of this result, in milliseconds. */
  interval?: (data: T) => number | false;
  load: (client: Client, signal: AbortSignal) => Promise<T>;
  /** How long a result counts as current, in milliseconds. A few seconds by default. */
  staleTime?: number;
  gcTime?: number;
  /** What the sample installation shows, which never sends a request. */
  sample: (simulation: Simulation) => T;
}

/** What one read found, and how to read it again. */
interface Reply<T> {
  data: T | undefined;
  error: Error | null;
  reading: boolean;
  retry: () => void;
}

/** Read one resource while this screen is in front, keeping the last result meanwhile. */
export function useRead<T>({
  profile,
  resource,
  interval,
  load,
  sample,
  staleTime,
  gcTime,
}: Resource<T>): Reply<T> {
  const query = useLive<T>(profile, (login) => ({
    ...profiles.read(login, resource, load),
    ...(staleTime === undefined ? {} : { staleTime }),
    ...(gcTime === undefined ? {} : { gcTime }),
    refetchInterval: ({ state }) =>
      state.data !== undefined && interval !== undefined ? interval(state.data) : false,
    retryOnMount: ({ state }) => !withdrawn(state.error),
    refetchOnMount: ({ state }) => !withdrawn(state.error),
  }));
  if (profile.origin === undefined)
    return {
      data: sample(profile.simulation),
      error: null,
      reading: false,
      retry: () => undefined,
    };
  const { data, error, isFetching, refetch } = query;
  return {
    data,
    error,
    reading: isFetching,
    retry: () => {
      refetch().catch(reportFailure);
    },
  };
}

/** Show a reply once it has data, or why it doesn’t. Older data stays while the daemon is unreachable or updating. */
export function Shown<T>({
  reply: { data: latest, error, reading, retry },
  label,
  children,
}: {
  reply: Reply<T>;
  /** What is being read, such as "deployments". */
  label: string;
  children: (value: T, latest: T) => ReactNode;
}) {
  const { update } = useOpenProfile();
  const data = useOriginal(latest);
  const editing = useEditing();
  if (
    data !== undefined &&
    (error === null ||
      error instanceof Unreachable ||
      update !== undefined ||
      (editing && !withdrawn(error)))
  )
    return children(data, latest ?? data);
  if (error === null) return <Loading label={label} />;
  return <ReadFailed label={label} error={error} reading={reading} retry={retry} />;
}

/** Read one resource and show it. */
export function Read<T>({
  label,
  children,
  ...resource
}: Resource<T> & { label: string; children: (value: T, latest: T) => ReactNode }) {
  return (
    <Shown reply={useRead(resource)} label={label}>
      {children}
    </Shown>
  );
}

/** Access that ended stays refused until someone asks again. */
function withdrawn(error: Error | null): boolean {
  return error instanceof ResourceUnavailable || error instanceof PermissionDenied;
}

export function LogLink({
  profile,
  environment,
}: {
  profile: string;
  environment: Schemas["EnvironmentSummary"];
}) {
  return (
    <Row
      title="Service logs"
      icon="terminal"
      hint="Shows recent output from this environment"
      onPress={() => {
        router.push({
          pathname: "/profiles/[profile]/applications/[application]/[environment]/logs",
          params: {
            profile: profile,
            application: environment.application_id,
            environment: environment.id,
          },
        });
      }}
    />
  );
}

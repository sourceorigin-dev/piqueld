import type { Client, Schemas } from "@piqueld/client";
import { useQuery } from "@tanstack/react-query";
import { router, useIsFocused, useLocalSearchParams } from "expo-router";
import type { ReactNode } from "react";
import { Alert, Keyboard, Share } from "react-native";

import { dashboard } from "./deployments.ts";
import { refresh, profiles, type ViewProfile } from "./profileScreen.tsx";
import { samplePreviews } from "./sample.ts";
import type { Profile } from "./profiles.ts";
import { PermissionDenied, ResourceUnavailable, Unreachable } from "./session.ts";
import { Button, Loading, Row, Section } from "./ui.tsx";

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

export function ActivityLink({
  id,
  environment,
  builds = false,
}: {
  id: string;
  builds?: boolean;
  environment?: Schemas["EnvironmentSummary"];
}) {
  return (
    <Row
      title={builds ? "Builds and jobs" : "Activity"}
      icon={builds ? "hammer" : "clock.arrow.circlepath"}
      hint={
        builds
          ? "Shows recent builds and job output for this environment"
          : "Shows events, builds, jobs and analytics"
      }
      onPress={() => {
        router.push({
          pathname: "/profiles/[profile]/activity",
          params: {
            profile: id,
            ...(builds ? { view: "builds" } : {}),
            ...(environment === undefined
              ? {}
              : { application: environment.application_id, environment: environment.id }),
          },
        });
      }}
    />
  );
}

/** Resolve the route's IDs within this login's applications, reading a preview when needed. */
export function useSelection(profile: ViewProfile) {
  const params = useLocalSearchParams<{
    application: string;
    environment?: string;
    deployment: string;
  }>();
  const focused = useIsFocused();
  const application = profile.applications.find((app) => app.id === params.application);
  const listed = application?.environments.find(
    (env) => env.id === params.environment && env.application_id === application.id,
  );
  const missing = params.environment !== undefined && listed === undefined;
  const live = profile.origin !== undefined && application !== undefined && missing;
  const preview = useQuery(
    {
      ...profiles.preview(profile as Profile, {
        application: params.application,
        environment: params.environment ?? "",
      }),
      enabled: live,
      subscribed: live && focused,
    },
    profiles.queries,
  );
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

export function PageActions({
  profile,
  application,
  environment,
  deployment,
}: {
  profile: Pick<ViewProfile, "id" | "origin">;
  application?: string;
  environment?: Schemas["EnvironmentSummary"];
  deployment?: string | undefined;
}) {
  if (profile.origin === undefined) return null;
  const url = dashboard(profile.origin, application, environment, deployment);
  return (
    <Section>
      <Row
        title="Refresh"
        icon="arrow.clockwise"
        onPress={() => {
          void refresh(profile.id);
        }}
      />
      <Row
        title="Share link"
        icon="square.and.arrow.up"
        detail={new URL(url).host}
        hint="Share a link that opens in a browser. Recipients need their own access."
        onPress={() => {
          void Share.share({ url }).catch(() => {
            Alert.alert("Couldn’t share the link", "Try again from this screen.");
          });
        }}
      />
    </Section>
  );
}

interface ReadProps<T> {
  resource: string;
  interval?: (data: T) => number | false;
  label: string;
  load: (client: Client, signal: AbortSignal) => Promise<T>;
  children: (value: T) => ReactNode;
}

/** Keep sample screens entirely outside the authenticated query cache. */
export function Read<T>({
  profile,
  sample,
  ...props
}: ReadProps<T> & { profile: ViewProfile | Profile; sample: () => T }) {
  return profile.origin === undefined ? (
    props.children(sample())
  ) : (
    <Remote profile={profile} {...props} />
  );
}

/** Keep the last result on screen while it refreshes or the daemon is unreachable. */
function Remote<T>({
  profile,
  resource,
  interval,
  label,
  load,
  children,
}: ReadProps<T> & { profile: Profile }) {
  const focused = useIsFocused();
  const query = useQuery(
    {
      ...profiles.read(profile, resource, load),
      subscribed: focused,
      refetchInterval: ({ state }) =>
        state.data !== undefined && interval !== undefined ? interval(state.data) : false,
      retryOnMount: ({ state }) => !withdrawn(state.error),
      refetchOnMount: ({ state }) => !withdrawn(state.error),
    },
    profiles.queries,
  );
  const { data, error } = query;
  if (data !== undefined && (error === null || error instanceof Unreachable)) return children(data);
  if (error === null) return <Loading label={label} />;
  return (
    <Section footer={error.message}>
      <Button
        title={query.isFetching ? "Trying again…" : "Try again"}
        disabled={query.isFetching}
        onPress={() => {
          void query.refetch();
        }}
      />
    </Section>
  );
}

/** Access that ended stays refused until someone asks again. */
function withdrawn(error: Error | null) {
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
          pathname: "/profiles/[profile]/applications/[application]/[environment]",
          params: {
            profile: profile,
            application: environment.application_id,
            environment: environment.id,
            view: "logs",
          },
        });
      }}
    />
  );
}

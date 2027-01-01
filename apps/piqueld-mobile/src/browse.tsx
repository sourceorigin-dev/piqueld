import type { Client, Schemas } from "@piqueld/client";
import { useQuery } from "@tanstack/react-query";
import { router, useLocalSearchParams, useRoute } from "expo-router";
import type { ReactNode } from "react";
import { Keyboard } from "react-native";

import { DashboardLinks } from "./dashboard.tsx";
import { dashboard } from "./deployments.ts";
import { refresh, profiles, useProfileVisible, type ViewProfile } from "./profileScreen.tsx";
import { samplePreviews } from "./sample.ts";
import type { Profile } from "./profiles.ts";
import { ResourceUnavailable } from "./session.ts";
import { Button, Row, Section } from "./ui.tsx";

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

/** Resolve route IDs only within this login's visible applications. */
export function useSelection(profile: ViewProfile) {
  const params = useLocalSearchParams<{
    application: string;
    environment: string;
    deployment: string;
  }>();
  const application = profile.applications.find((app) => app.id === params.application);
  const preview =
    profile.origin === undefined
      ? samplePreviews.find(
          ({ preview }) =>
            preview.id === params.environment && preview.application_id === application?.id,
        )
      : undefined;
  const environment =
    preview === undefined
      ? application?.environments.find(
          (env) => env.id === params.environment && env.application_id === application.id,
        )
      : { ...preview.preview, status: preview.status };
  return { application, environment, deployment: params.deployment };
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

export function Dashboard({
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
  const link = dashboard("", application, environment, deployment);
  const links: Record<string, string> = { "Open in dashboard": link };
  if (deployment !== undefined) links["Release snapshot"] = link + "?tab=snapshot";
  else if (environment !== undefined) {
    links.Terminal = link + "?tab=terminal";
    links["Environment settings"] = link + "?tab=settings";
  } else if (application !== undefined) {
    links["Services, jobs and volumes"] = link + "?tab=services";
    links["Routes and links"] = link + "?tab=networking";
    links["Variables and secrets"] = link + "?tab=configuration";
    links["Repository and settings"] = link + "?tab=settings";
  }
  return (
    <>
      <Section>
        <Button
          title="Refresh"
          onPress={() => {
            void refresh(profile.id);
          }}
        />
      </Section>
      <DashboardLinks profile={profile} links={links} />
    </>
  );
}

interface ReadProps<T> {
  resource: string;
  interval?: (data: T) => number | false;
  sensitive?: boolean;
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

/** Retry transient failures on mount, but keep access errors visible until the next visit. */
function retryOnMount({ state }: { state: { error: Error | null } }) {
  return !(state.error instanceof ResourceUnavailable);
}

function Remote<T>({
  profile,
  resource,
  interval,
  sensitive,
  label,
  load,
  children,
}: ReadProps<T> & { profile: Profile }) {
  const visible = useProfileVisible();
  const route = useRoute();

  const query = useQuery(
    {
      ...profiles.read(profile, `${resource}/${route.key}`, load),
      subscribed: visible,
      ...(sensitive === true ? { gcTime: 0 } : {}),
      refetchInterval: ({ state }) =>
        state.status === "success" && state.data !== undefined && interval !== undefined
          ? interval(state.data.result)
          : false,
      staleTime: 0,
      retryOnMount,
      refetchOnMount: retryOnMount,
    },
    profiles.queries,
  );
  if (query.isError && !query.isFetching)
    return (
      <Section footer={query.error.message}>
        <Button
          title="Try again"
          onPress={() => {
            void query.refetch();
          }}
        />
      </Section>
    );
  if (!query.isSuccess || !visible)
    return (
      <Section>
        <Row title={`Reading ${label}`} busy />
      </Section>
    );
  return children(query.data.result);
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

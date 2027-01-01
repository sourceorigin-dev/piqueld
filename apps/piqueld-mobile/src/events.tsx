import { settle, type Schemas } from "@piqueld/client";
import { router, Stack } from "expo-router";
import { useState } from "react";

import { deploymentLink } from "./browse.tsx";
import { validDeploymentId } from "./deployments.ts";
import { HeaderItems, type HeaderItem } from "./header.tsx";
import { List, usePages } from "./list.tsx";
import type { ViewProfile } from "./profileScreen.tsx";
import { sampleEvents } from "./sample.ts";
import { envelope, failure } from "./session.ts";
import { day } from "./time.ts";
import { Empty, Entry } from "./ui.tsx";

/** Which events to show: those of the whole installation, unless narrowed. */
export interface Scope {
  profile: ViewProfile;
  environment?: Schemas["EnvironmentSummary"] | undefined;
  /** One deployment, or one attempt of it. */
  operation?: string | undefined;
  attempt?: number | undefined;
}

const filters = ["Everything", "Failures", "Daemon"] as const;

/** An application and environment by name, as far as this account can see them. */
export function subject(
  profile: ViewProfile,
  application: string | null | undefined,
  environment: string | null | undefined,
) {
  const app = profile.applications.find(
    (item) => item.id === application || item.environments.some((env) => env.id === environment),
  );
  const env = app?.environments.find((item) => item.id === environment);
  const names = [app?.name ?? application, env?.name ?? environment].filter(Boolean);
  return names.length === 0 ? "Application" : names.join(" / ");
}

/** What happened, newest first, a screen of its own. */
export function Events({
  profile,
  environment,
  operation,
  attempt,
  actions = [],
}: Scope & {
  /** More header buttons. */
  actions?: readonly HeaderItem[];
}) {
  const [filter, setFilter] = useState<(typeof filters)[number]>("Everything");
  const [search, setSearch] = useState("");
  const errors_only = filter === "Failures";
  const daemon = filter === "Daemon";
  const within = (event: Schemas["Event"]) =>
    (environment === undefined || event.environment_id === environment.id) &&
    (operation === undefined || event.operation_id === operation) &&
    (attempt === undefined || event.attempt === attempt);
  const pages = usePages<Schemas["Event"]>({
    profile,
    resource: `events/${environment?.id ?? ""}/${operation ?? ""}/${String(attempt ?? "")}/${filter}`,
    interval: 10_000,
    sample: () =>
      sampleEvents.filter(
        (event) =>
          within(event) && (!errors_only || failed(event)) && (!daemon || event.scope === "daemon"),
      ),
    load: async (client, signal, cursor) => {
      const result = await settle(
        client.GET("/api/v1/events", {
          signal,
          params: {
            query: {
              descending: true,
              limit: 50,
              errors_only,
              ...(operation === undefined ? {} : { operation_id: operation }),
              ...(attempt === undefined ? {} : { attempt }),
              ...(daemon ? { scope: "daemon" as const } : {}),
              ...(environment === undefined ? {} : { environment_id: environment.id }),
              ...(cursor === undefined ? {} : { cursor }),
            },
          },
        }),
      );
      if (!result.ok) throw failure(result.failure);
      const data = envelope(result.data);
      if (!Array.isArray(data?.items) || data.items.some((item) => !within(item)))
        throw new Error("The dashboard returned unexpected events.");
      return { items: data.items, next: data.next_cursor };
    },
  });
  const term = search.trim().toLowerCase();
  const choices =
    environment === undefined && operation === undefined ? filters : filters.slice(0, 2);
  return (
    <>
      <Stack.SearchBar
        placeholder="Find an event"
        placement="integratedButton"
        autoCapitalize="none"
        onChangeText={({ nativeEvent }) => {
          setSearch(nativeEvent.text);
        }}
      />
      <HeaderItems
        items={[
          ...actions,
          {
            title: "Filter events",
            icon:
              filter === "Everything"
                ? "line.3.horizontal.decrease"
                : "line.3.horizontal.decrease.circle.fill",
            items: choices.map((title) => ({
              title,
              on: title === filter,
              run: () => {
                setFilter(title);
              },
            })),
          },
        ]}
      />
      <List
        pages={pages}
        label="events"
        rowKey={({ id }) => String(id)}
        group={({ created_at_ms }) => day(created_at_ms)}
        matches={
          term === ""
            ? undefined
            : (event) => JSON.stringify(describe(profile, event)).toLowerCase().includes(term)
        }
        empty={
          <Empty
            icon="clock.arrow.circlepath"
            title={
              term === "" && filter === "Everything" ? "Nothing has happened yet" : "No matches"
            }
          />
        }
        row={(event) => <EventRow profile={profile} event={event} within={operation} />}
      />
    </>
  );
}

function failed(event: Schemas["Event"]) {
  return typeof event.error_code === "string" || typeof event.diagnostic?.id === "string";
}

function describe(profile: ViewProfile, event: Schemas["Event"]) {
  const { scope, kind, diagnostic, message, resource, error_code, application_id, environment_id } =
    event;
  return {
    subject: scope === "daemon" ? "Daemon" : subject(profile, application_id, environment_id),
    title: kind.charAt(0).toUpperCase() + kind.slice(1).replaceAll("_", " "),
    detail: [
      diagnostic?.summary ?? message,
      resource,
      diagnostic === undefined || diagnostic === null ? error_code : null,
    ]
      .filter(Boolean)
      .join("\n"),
  };
}

/** One event. It opens its diagnostic, or the deployment it is part of. */
function EventRow({
  profile,
  event,
  within,
}: {
  profile: ViewProfile;
  event: Schemas["Event"];
  /** The deployment the list is already about, which a row doesn’t open again. */
  within: string | undefined;
}) {
  const { detail, ...names } = describe(profile, event);
  const { application_id, environment_id, operation_id, diagnostic } = event;
  const open =
    typeof diagnostic?.id === "string"
      ? {
          hint: "Shows the causes and what to do",
          onPress: () => {
            router.push({
              pathname: "/profiles/[profile]/diagnostic",
              params: { profile: profile.id, id: diagnostic.id },
            });
          },
        }
      : typeof application_id === "string" &&
          typeof environment_id === "string" &&
          validDeploymentId(operation_id) &&
          operation_id !== within
        ? deploymentLink(profile.id, application_id, environment_id, operation_id)
        : {};
  return (
    <Entry
      {...names}
      time={event.created_at_ms}
      tone={failed(event) ? "bad" : "muted"}
      {...(detail === "" ? {} : { detail })}
      {...open}
    />
  );
}

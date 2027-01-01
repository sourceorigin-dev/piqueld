import type { Schemas } from "@piqueld/client";
import { router, Stack } from "expo-router";
import { useState } from "react";

import { deploymentLink, Unavailable } from "./browse.tsx";
import { validDeploymentId } from "./deployments.ts";
import {
  canReadEvents,
  describe,
  eventHistory,
  failed,
  filters,
  matchesEvent,
  type EventScope,
} from "./eventHistory.ts";
import { HeaderItems, type HeaderItem } from "./header.tsx";
import { List, usePages } from "./list.tsx";
import type { ViewProfile } from "./profileScreen.tsx";
import { day } from "./time.ts";
import { Empty, Entry, Screen } from "./ui.tsx";

export interface Scope extends EventScope {
  profile: ViewProfile;
}

interface Props extends Scope {
  actions?: readonly HeaderItem[];
}

/** What happened, newest first, a screen of its own. */
export function Events(props: Props) {
  if (props.application !== undefined && !canReadEvents(props.profile, props.application))
    return (
      <Screen>
        <Unavailable />
      </Screen>
    );
  return <EventList {...props} />;
}

function EventList({ profile, actions = [], ...scope }: Props) {
  const [filter, setFilter] = useState<(typeof filters)[number]>("Everything");
  const [search, setSearch] = useState("");
  const pages = usePages({ profile, ...eventHistory(scope, filter) });
  const term = search.trim().toLowerCase();
  const choices =
    scope.application === undefined &&
    scope.environment === undefined &&
    scope.operation === undefined
      ? filters
      : filters.slice(0, 2);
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
        matches={term === "" ? undefined : (event) => matchesEvent(profile, event, term)}
        empty={
          <Empty
            icon="clock.arrow.circlepath"
            title={
              term === "" && filter === "Everything" ? "Nothing has happened yet" : "No matches"
            }
          />
        }
        row={(event) => <EventRow profile={profile} event={event} within={scope.operation} />}
      />
    </>
  );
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

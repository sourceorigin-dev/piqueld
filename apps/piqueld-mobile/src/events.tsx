import { router } from "expo-router";
import { settle, type Schemas } from "@piqueld/client";
import { useState } from "react";
import { Alert } from "react-native";

import { Read } from "./browse.tsx";
import { Menu, Search } from "./filters.tsx";
import { usePages, type Scope } from "./history.tsx";
import { sampleEvents } from "./sample.ts";
import { envelope, failure } from "./session.ts";
import { Entry, Row, Section } from "./ui.tsx";

const choices = ["All events", "Failures", "Daemon"] as const;
type Filter = (typeof choices)[number];
export function Events({
  profile,
  environment,
  operation,
  attempt,
  current,
}: Scope & { operation?: string; attempt?: number | undefined; current?: string }) {
  const [filter, setFilter] = useState<Filter>("All events");
  const [search, setSearch] = useState("");
  const pages = usePages<string>("events", profile);
  const { cursor } = pages;
  const errors_only = filter === "Failures";
  const daemon = filter === "Daemon";
  function matches(event: Schemas["Event"]) {
    return (
      (environment === undefined || event.environment_id === environment.id) &&
      (operation === undefined || event.operation_id === operation) &&
      (attempt === undefined || event.attempt === attempt)
    );
  }
  return (
    <>
      {operation === undefined ? (
        <Menu
          label="Show events"
          choices={environment === undefined ? choices : choices.slice(0, 2)}
          value={filter}
          onChange={(choice) => {
            setFilter(choice);
            pages.reset();
          }}
        />
      ) : (
        <Section>
          <Row
            title={
              attempt === undefined ? "Operation events" : `Events for attempt ${String(attempt)}`
            }
            detail={operation}
          />
        </Section>
      )}
      <Search label="Search this page of events" value={search} onChange={setSearch} />
      {pages.newer}
      <Read<Schemas["Envelope_Page_Event"]["data"]>
        profile={profile}
        label="events"
        sensitive
        resource={`events/${environment?.id ?? ""}/${operation ?? ""}/${String(attempt ?? "")}/${filter}/${cursor ?? ""}`}
        sample={() => ({
          items: sampleEvents.filter(
            (event) =>
              matches(event) &&
              (!errors_only ||
                typeof event.error_code === "string" ||
                typeof event.diagnostic?.id === "string") &&
              (!daemon || event.scope === "daemon"),
          ),
        })}
        load={async (client, signal) => {
          const result = await settle(
            client.GET("/api/v1/events", {
              signal,
              params: {
                query: {
                  descending: true,
                  limit: 30,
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
          if (!Array.isArray(data?.items) || data.items.some((item) => !matches(item)))
            throw new Error("The dashboard returned unexpected events.");
          return data;
        }}
      >
        {({ items, next_cursor }) => {
          const rows = items.flatMap((event) => {
            const app = profile.applications.find((app) => app.id === event.application_id);
            const env = app?.environments.find((env) => env.id === event.environment_id);
            const subject =
              event.scope === "daemon"
                ? "Daemon"
                : [
                    app?.name ?? event.application_id ?? "Application",
                    env?.name ?? event.environment_id,
                  ]
                    .filter(Boolean)
                    .join(" / ");
            const title =
              event.kind.charAt(0).toUpperCase() + event.kind.slice(1).replaceAll("_", " ");
            const diagnostic = event.diagnostic;
            const detail = [diagnostic?.summary ?? event.message, event.resource]
              .filter(Boolean)
              .join("\n");
            const more = [
              diagnostic?.code ?? event.error_code,
              ...(diagnostic?.causes ?? []),
              diagnostic?.next_action,
              event.operation_id,
              typeof event.attempt === "number" ? `Attempt ${String(event.attempt)}` : null,
              new Date(event.created_at_ms).toLocaleString(),
            ]
              .filter(Boolean)
              .join("\n");
            if (
              ![subject, title, event.kind, detail, more]
                .join(" ")
                .toLowerCase()
                .includes(search.trim().toLowerCase())
            )
              return [];
            return [
              <Entry
                key={event.id}
                subject={subject}
                title={title}
                time={event.created_at_ms}
                tone={
                  typeof event.error_code === "string" ||
                  (diagnostic !== null && diagnostic !== undefined)
                    ? "bad"
                    : "muted"
                }
                {...(detail === "" ? {} : { detail })}
                hint="Shows event details"
                onPress={() => {
                  if (typeof diagnostic?.id === "string" && diagnostic.id !== current) {
                    router.push({
                      pathname: "/profiles/[profile]/activity",
                      params: { profile: profile.id, diagnostic: diagnostic.id },
                    });
                    return;
                  }
                  Alert.alert(title, [subject, detail, more].filter(Boolean).join("\n\n"));
                }}
              />,
            ];
          });
          return (
            <>
              <Section plain>
                {rows.length === 0 ? (
                  <Row title={items.length === 0 ? "No events found" : "No matches on this page"} />
                ) : (
                  rows
                )}
              </Section>
              {pages.older(next_cursor)}
            </>
          );
        }}
      </Read>
      {pages.reload}
    </>
  );
}

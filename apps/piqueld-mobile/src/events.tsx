import { settle, type Schemas } from "@piqueld/client";
import { useState } from "react";
import { Alert } from "react-native";

import { Read, refresh } from "./browse.tsx";
import { Filters, Search } from "./filters.tsx";
import type { ViewProfile } from "./profileScreen.tsx";
import { sampleEvents } from "./sample.ts";
import { envelope, failure } from "./session.ts";
import { Button, Entry, Row, Section } from "./ui.tsx";

const choices = ["All events", "Failures", "Daemon"] as const;
type Filter = (typeof choices)[number];
export interface Scope {
  profile: ViewProfile;
  environment: Schemas["EnvironmentSummary"] | undefined;
}

export function Events({ profile, environment }: Scope) {
  const [filter, setFilter] = useState<Filter>("All events");
  const [search, setSearch] = useState("");
  const [pages, setPages] = useState<string[]>([]);
  const cursor = pages.at(-1);
  const errors_only = filter === "Failures";
  const daemon = filter === "Daemon";
  return (
    <>
      <Filters
        choices={environment === undefined ? choices : choices.slice(0, 2)}
        value={filter}
        onChange={(choice) => {
          setFilter(choice);
          setPages([]);
        }}
      />
      <Search label="Search this page of events" value={search} onChange={setSearch} />
      {cursor === undefined ? null : (
        <Section>
          <Button
            title="Newer events"
            onPress={() => {
              setPages(pages.slice(0, -1));
            }}
          />
        </Section>
      )}
      <Read<Schemas["Envelope_Page_Event"]["data"]>
        profile={profile}
        label="events"
        sensitive
        resource={`events/${environment?.id ?? ""}/${filter}/${cursor ?? ""}`}
        sample={() => ({
          items: sampleEvents.filter(
            (event) =>
              (environment === undefined || event.environment_id === environment.id) &&
              (!errors_only || event.diagnostic !== undefined) &&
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
                  ...(daemon ? { scope: "daemon" as const } : {}),
                  ...(environment === undefined ? {} : { environment_id: environment.id }),
                  ...(cursor === undefined ? {} : { cursor }),
                },
              },
            }),
          );
          if (!result.ok) throw failure(result.failure);
          const data = envelope(result.data);
          if (
            !Array.isArray(data?.items) ||
            data.items.some(
              (item) => environment !== undefined && item.environment_id !== environment.id,
            )
          )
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
              {typeof next_cursor === "string" ? (
                <Section>
                  <Button
                    title="Older events"
                    onPress={() => {
                      setPages([...pages, next_cursor]);
                    }}
                  />
                </Section>
              ) : null}
            </>
          );
        }}
      </Read>
      {profile.origin === undefined ? null : (
        <Section>
          <Button
            title="Refresh"
            onPress={() => {
              setPages([]);
              refresh(profile.id);
            }}
          />
        </Section>
      )}
    </>
  );
}

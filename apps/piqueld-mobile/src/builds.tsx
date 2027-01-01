import { settle, type Schemas } from "@piqueld/client";
import { useState } from "react";
import { Text, View } from "react-native";

import { Read } from "./browse.tsx";
import { outcome } from "./deploymentStatus.ts";
import { subject, usePages, type Scope } from "./history.tsx";
import { sampleBuilds, sampleOutput } from "./sample.ts";
import { envelope, failure } from "./session.ts";
import { usePalette } from "./theme.ts";
import { Entry, Row, Section } from "./ui.tsx";

export function Builds({ profile, environment }: Scope) {
  const pages = usePages<string>("builds", profile);
  const { cursor } = pages;
  const [selected, setSelected] = useState<number>();
  return (
    <>
      {pages.newer}
      <Read<Schemas["Envelope_Page_BuildRecord"]["data"]>
        profile={profile}
        label="builds and jobs"
        sensitive
        resource={`builds/${environment?.id ?? ""}/${cursor ?? ""}`}
        sample={() => ({
          items: sampleBuilds.filter(
            (item) => environment === undefined || item.environment_id === environment.id,
          ),
        })}
        load={async (client, signal) => {
          const result = await settle(
            client.GET("/api/v1/builds", {
              signal,
              params: {
                query: {
                  limit: 30,
                  ...(cursor === undefined ? {} : { cursor }),
                  ...(environment === undefined ? {} : { environment_id: environment.id }),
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
            throw new Error("The dashboard returned unexpected builds.");
          return data;
        }}
      >
        {({ items, next_cursor }) => (
          <>
            <Section plain>
              {items.length === 0 ? <Row title="No builds or jobs yet" /> : null}
              {items.map((item) => {
                const status = outcome(item.state);
                const open = selected === item.id;
                const name =
                  typeof item.job === "string" ? `Job • ${item.job}` : `Build • ${item.service}`;
                const detail = [
                  name,
                  item.commit?.slice(0, 8),
                  typeof item.exit_code === "number" ? `Exit ${String(item.exit_code)}` : null,
                  item.log_expired ? "Output expired" : null,
                ]
                  .filter(Boolean)
                  .join("   ");
                return (
                  <View key={item.id}>
                    <Entry
                      subject={subject(profile, item.environment_id)}
                      title={`#${String(item.id)}  ${status.label}`}
                      time={item.started_at_ms}
                      tone={status.tone}
                      detail={detail}
                      {...(item.log_expired
                        ? {}
                        : {
                            hint: open ? "Hides output" : "Shows captured output",
                            onPress: () => {
                              setSelected(open ? undefined : item.id);
                            },
                          })}
                    />
                    {open && !item.log_expired ? <Output profile={profile} id={item.id} /> : null}
                  </View>
                );
              })}
            </Section>
            {pages.older(next_cursor)}
          </>
        )}
      </Read>
      {pages.reload}
    </>
  );
}

function Output({ profile, id }: { profile: Scope["profile"]; id: number }) {
  const palette = usePalette();
  const pages = usePages<number>("output", profile);
  const before = pages.cursor;
  return (
    <Read<Schemas["BuildLogPage"]>
      profile={profile}
      label="output"
      sensitive
      resource={`build-output/${String(id)}/${String(before)}`}
      sample={() => sampleOutput(id)}
      load={async (client, signal) => {
        const result = await settle(
          client.GET("/api/v1/builds/{id}/logs", {
            params: { path: { id }, query: before === undefined ? {} : { before } },
            signal,
          }),
        );
        if (!result.ok) throw failure(result.failure);
        const data = envelope(result.data);
        if (!Array.isArray(data?.items))
          throw new Error("The dashboard returned invalid build output.");
        return data;
      }}
    >
      {(page) => (
        <View style={{ gap: 8, paddingBottom: 16 }}>
          {pages.older(page.previous_offset)}
          {page.expired || page.items.length === 0 ? (
            <Row title={page.expired ? "Output expired" : "No output recorded"} />
          ) : (
            <Text
              selectable
              style={{
                fontFamily: "Menlo",
                fontSize: 13,
                lineHeight: 19,
                padding: 12,
                backgroundColor: palette.surface,
                color: palette.ink,
              }}
            >
              {page.items.map((chunk) => (
                <Text
                  key={chunk.offset}
                  style={{ color: chunk.stream === "stderr" ? palette.tone.bad : palette.ink }}
                >
                  {chunk.text}
                </Text>
              ))}
            </Text>
          )}
          {page.truncated ? (
            <Row title="Output truncated" detail="The build reached the daemon’s output limit." />
          ) : null}
          {pages.newer}
        </View>
      )}
    </Read>
  );
}

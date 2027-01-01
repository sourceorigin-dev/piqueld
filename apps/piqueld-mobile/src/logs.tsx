import { settle, type Schemas } from "@piqueld/client";
import { useState } from "react";
import { StyleSheet, Text, View } from "react-native";

import { Read } from "./browse.tsx";
import { Filters, Search, Menu } from "./filters.tsx";
import type { EnvironmentProps } from "./runtime.tsx";
import { sampleLogs } from "./sample.ts";
import { envelope, failure } from "./session.ts";
import { usePalette } from "./theme.ts";
import { Button, Row, Section } from "./ui.tsx";

const streams = ["All output", "stdout", "stderr"] as const;

const windows = ["15 minutes", "1 hour", "6 hours", "24 hours"] as const;
const seconds = { "15 minutes": 900, "1 hour": 3600, "6 hours": 21600, "24 hours": 86400 };
const limits = ["50 lines", "100 lines", "200 lines"] as const;

interface Selection {
  service: string | undefined;
  onSelect: (service: string | undefined) => void;
}

export function Logs({ profile, environment, service, onSelect }: EnvironmentProps & Selection) {
  const [period, setPeriod] = useState<(typeof windows)[number]>("1 hour");
  const [limit, setLimit] = useState<(typeof limits)[number]>("100 lines");
  const [stream, setStream] = useState<(typeof streams)[number]>("All output");
  const [search, setSearch] = useState("");
  const [follow, setFollow] = useState(false);
  return (
    <>
      {service === undefined ? null : (
        <Section>
          <Row
            title={service}
            icon="terminal"
            value="All services"
            hint="Clears the service filter"
            onPress={() => {
              onSelect(undefined);
            }}
          />
        </Section>
      )}
      <View style={styles.tools}>
        <Search label="Service, task or message" value={search} onChange={setSearch} />
        <Filters choices={streams} value={stream} onChange={setStream} />
        <View style={styles.menus}>
          <Menu label="Time range" choices={windows} value={period} onChange={setPeriod} />
          <Menu label="Maximum lines" choices={limits} value={limit} onChange={setLimit} />
        </View>
      </View>
      {profile.origin === undefined ? null : (
        <Section footer="Refreshing can skip output between checks.">
          <Button
            title={follow ? "Pause updates" : "Update every 5 seconds"}
            onPress={() => {
              setFollow(!follow);
            }}
          />
        </Section>
      )}
      <Read<Schemas["ApplicationLogs"]>
        profile={profile}
        label="service logs"
        sensitive
        resource={`logs/${environment.id}/${service ?? ""}/${stream}/${period}/${limit}`}
        interval={() => (follow ? 5000 : false)}
        sample={() => sampleLogs(environment, stream, service)}
        load={async (client, signal) => {
          const result = await settle(
            client.GET("/api/v1/environments/{id}/logs", {
              params: {
                path: { id: environment.id },
                query: {
                  tail: parseInt(limit, 10),
                  since_seconds: seconds[period],
                  ...(service === undefined ? {} : { service }),
                  ...(stream === "All output" ? {} : { stream }),
                },
              },
              signal,
            }),
          );
          if (!result.ok) throw failure(result.failure);
          const data = envelope(result.data);
          if (
            !Array.isArray(data?.items) ||
            data.items.some((item) => service !== undefined && item.service !== service)
          )
            throw new Error("The dashboard returned invalid log output.");
          return data;
        }}
      >
        {(data) => <Output data={data} search={search} />}
      </Read>
    </>
  );
}

function Output({ data, search }: { data: Schemas["ApplicationLogs"]; search: string }) {
  const palette = usePalette();
  const term = search.trim().toLowerCase();
  const lines = data.items
    .filter((line) =>
      [line.message, line.service, line.task_id].some((value) =>
        value.toLowerCase().includes(term),
      ),
    )
    .reverse();
  return (
    <View style={styles.lines}>
      <Text
        style={{ color: palette.muted }}
      >{`${String(lines.length)} of ${String(data.items.length)} lines, newest first${data.truncated ? ". Older output omitted." : ""}`}</Text>
      {lines.length === 0 ? (
        <Row title={data.items.length === 0 ? "No output in this period" : "No matching lines"} />
      ) : null}
      {lines.map(({ timestamp, task_id, service, stream, message }, i) => {
        const date = new Date(timestamp);
        const time = Number.isNaN(date.getTime()) ? timestamp : date.toLocaleTimeString();
        return (
          <View key={i} style={styles.line}>
            <Text style={[styles.metadata, { color: palette.muted }]}>
              {time}{" "}
              <Text style={{ color: stream === "stderr" ? palette.tone.bad : palette.accent }}>
                {service} / {stream}
              </Text>{" "}
              {task_id.slice(0, 8)}
            </Text>
            <Text selectable style={[styles.output, { color: palette.ink }]}>
              {message}
            </Text>
          </View>
        );
      })}
    </View>
  );
}

const styles = StyleSheet.create({
  tools: { gap: 8 },
  menus: { flexDirection: "row", flexWrap: "wrap", justifyContent: "space-between" },
  lines: { gap: 16, paddingHorizontal: 4 },
  line: { gap: 4 },
  metadata: { fontSize: 13, fontVariant: ["tabular-nums"], fontWeight: "500" },
  output: { fontFamily: "Menlo", fontSize: 13, lineHeight: 19 },
});

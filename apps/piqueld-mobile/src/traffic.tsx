import { settle, type Schemas } from "@piqueld/client";
import { useState } from "react";
import { Pressable, StyleSheet, Text, View } from "react-native";

import { Read } from "./browse.tsx";
import { Menu } from "./filters.tsx";
import type { EnvironmentProps } from "./runtime.tsx";
import { sampleTraffic } from "./sample.ts";
import { envelope, failure } from "./session.ts";
import { usePalette } from "./theme.ts";
import { Row, Section } from "./ui.tsx";

const windows = ["24 hours", "7 days", "30 days"] as const;
const metrics = ["Requests", "Page views", "Visitors", "5xx"] as const;
const fields = {
  Requests: "requests",
  "Page views": "page_views",
  Visitors: "visitors",
  "5xx": "server_errors",
} as const;
type Metric = (typeof metrics)[number];
type Report = Schemas["TrafficReport"];

export function Traffic({ profile, environment }: EnvironmentProps) {
  const [period, setPeriod] = useState<(typeof windows)[number]>("24 hours");
  const [metric, setMetric] = useState<Metric>("Requests");
  const days = period === "24 hours" ? 1 : period === "7 days" ? 7 : 30;
  return (
    <>
      <View style={[styles.axis, { alignItems: "center" }]}>
        <Menu choices={metrics} label="Traffic metric" value={metric} onChange={setMetric} />
        <Menu choices={windows} label="Period" value={period} onChange={setPeriod} />
      </View>
      <Read<Report>
        profile={profile}
        resource={`traffic/${environment.id}/${period}`}
        label="traffic"
        sensitive
        interval={() => 60000}
        sample={() => sampleTraffic(days, environment)}
        load={async (client, signal) => {
          const until_ms = Date.now();
          const result = await settle(
            client.GET("/api/v1/environments/{id}/traffic", {
              params: {
                path: { id: environment.id },
                query: { since_ms: until_ms - days * 86400000, until_ms },
              },
              signal,
            }),
          );
          if (!result.ok) throw failure(result.failure);
          const data = envelope(result.data);
          if (
            !Array.isArray(data?.series) ||
            !Array.isArray(data.routes) ||
            !Array.isArray(data.pages) ||
            !Array.isArray(data.referrers)
          )
            throw new Error("The dashboard returned an invalid traffic report.");
          return data;
        }}
      >
        {(report) => <ReportView key={period} metric={metric} report={report} />}
      </Read>
    </>
  );
}

function Chart({ report, metric }: { report: Report; metric: Metric }) {
  const palette = usePalette();

  const [stamp, setStamp] = useState<number>();
  const { series, totals } = report;
  const index = series.findIndex((p) => p.start_ms === stamp);
  const selected = series[index];
  const field = fields[metric];
  const peak = Math.max(1, ...series.map((p) => p.counts[field]));
  const color = metric === "5xx" ? palette.tone.bad : palette.accent;
  const format = (ms: number) =>
    new Date(ms).toLocaleString([], {
      month: "short",
      day: "numeric",
      timeZone: "UTC",
      ...(report.bucket_ms < 86400000 ? { hour: "numeric" } : {}),
    });
  const label = selected === undefined ? "Period total" : format(selected.start_ms) + " UTC";
  const count = (selected?.counts ?? totals)[field].toLocaleString();
  const move = (next: number) => {
    setStamp(series[next]?.start_ms);
  };
  return (
    <View style={styles.chart}>
      <View style={styles.axis}>
        <Text style={[styles.count, { color: palette.ink }]}>{count}</Text>
        <Text style={{ color: palette.muted }}>{label}</Text>
      </View>

      <View
        accessible
        accessibilityRole="adjustable"
        accessibilityLabel={metric}
        accessibilityValue={{ text: `${label}, ${count}` }}
        accessibilityActions={[{ name: "increment" }, { name: "decrement" }, { name: "activate" }]}
        onAccessibilityAction={({ nativeEvent: { actionName } }) => {
          move(
            actionName === "increment"
              ? index + 1
              : actionName === "decrement"
                ? index === -1
                  ? series.length - 1
                  : index - 1
                : -1,
          );
        }}
        style={styles.bars}
      >
        {series.map((point) => (
          <Pressable
            key={point.start_ms}
            accessible={false}
            onPress={() => {
              setStamp(stamp === point.start_ms ? undefined : point.start_ms);
            }}
            style={styles.column}
          >
            <View
              style={{
                height:
                  point.counts[field] === 0 ? 1 : Math.max(3, (105 * point.counts[field]) / peak),
                backgroundColor: point.counts[field] === 0 ? palette.line : color,
                borderRadius: 3,
                opacity: selected === undefined || selected === point ? 1 : 0.26,
              }}
            />
          </Pressable>
        ))}
      </View>
      <View style={styles.axis}>
        <Text style={{ color: palette.muted }}>{format(report.since_ms)}</Text>
        <Text style={{ color: palette.muted }}>UTC</Text>
        <Text style={{ color: palette.muted }}>
          {format(series.at(-1)?.start_ms ?? report.until_ms)}
        </Text>
      </View>
    </View>
  );
}

function ReportView({ report, metric }: { report: Report; metric: Metric }) {
  const { totals, routes } = report;
  return (
    <>
      {report.counting ? null : (
        <Row title="Counting is off" detail="These are previously recorded requests." />
      )}
      <Chart report={report} metric={metric} />
      <Section title="Period totals">
        <Row title="Requests" value={totals.requests.toLocaleString()} />
        <Row title="Page views" value={totals.page_views.toLocaleString()} />
        <Row title="Visitors" value={totals.visitors.toLocaleString()} />
        <Row title="Client errors" value={totals.client_errors.toLocaleString()} />
        <Row
          title="Server errors"
          value={totals.server_errors.toLocaleString()}
          tone={totals.server_errors > 0 ? "bad" : "muted"}
        />
        {typeof totals.mean_duration_ms === "number" ? (
          <Row title="Mean response" value={`${totals.mean_duration_ms.toFixed(1)} ms`} />
        ) : null}
        <Row title="Sent" value={`${(totals.bytes_sent / 1048576).toFixed(1)} MiB`} />
      </Section>
      {routes.length === 0 ? null : (
        <Section title="Routes">
          {routes.map(({ hostname, service, counts }) => (
            <Row
              key={hostname + service}
              title={hostname}
              detail={`${service} • ${counts.server_errors.toLocaleString()} server errors`}
              value={`${counts.requests.toLocaleString()} requests`}
            />
          ))}
        </Section>
      )}
      {(["pages", "referrers"] as const).map((key) =>
        report[key].length === 0 ? null : (
          <Section key={key} title={key === "pages" ? "Top pages" : "Referring sites"}>
            {report[key].map((item) => (
              <Row
                key={item.value}
                title={item.value}
                value={`${item.page_views.toLocaleString()} views`}
              />
            ))}
          </Section>
        ),
      )}
    </>
  );
}

const styles = StyleSheet.create({
  chart: { gap: 10, paddingHorizontal: 3 },
  count: { fontSize: 32, fontWeight: "700", fontVariant: ["tabular-nums"], letterSpacing: -1 },
  axis: {
    flexDirection: "row",
    alignItems: "baseline",
    justifyContent: "space-between",
    flexWrap: "wrap",
    gap: 6,
  },
  bars: { flexDirection: "row", height: 108 },
  column: { flex: 1, paddingHorizontal: 1.5, justifyContent: "flex-end" },
});

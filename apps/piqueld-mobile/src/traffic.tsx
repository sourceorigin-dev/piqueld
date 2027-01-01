import { settle, type Schemas } from "@piqueld/client";
import { useState } from "react";
import { Pressable, StyleSheet, Text, View } from "react-native";

import { Read } from "./browse.tsx";
import { periods, daysIn } from "./filters.tsx";
import { HeaderItems } from "./header.tsx";
import type { EnvironmentProps } from "./environment.tsx";
import { sampleTraffic } from "./sample.ts";
import { envelope, failure } from "./session.ts";
import { usePalette } from "./theme.ts";
import { Row, Section, size } from "./ui.tsx";

const metrics = ["Requests", "Page views", "Visitors", "Server errors"] as const;
const fields = {
  Requests: "requests",
  "Page views": "page_views",
  Visitors: "visitors",
  "Server errors": "server_errors",
} as const;
type Metric = (typeof metrics)[number];

type Report = Schemas["TrafficReport"];

export function Traffic({ profile, environment }: EnvironmentProps) {
  const [period, setPeriod] = useState<(typeof periods)[number]>("24 hours");
  const [metric, setMetric] = useState<Metric>("Requests");
  const days = daysIn[period];
  return (
    <>
      <HeaderItems
        items={[
          {
            title: "Period",
            icon: "calendar",
            items: periods.map((title) => ({
              title,
              on: title === period,
              run: () => {
                setPeriod(title);
              },
            })),
          },
        ]}
      />
      <Read<Report>
        profile={profile}
        resource={`traffic/${environment.id}/${period}`}
        label="traffic"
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
        {(report) => (
          <ReportView
            key={period}
            period={period}
            metric={metric}
            onMetric={setMetric}
            report={report}
          />
        )}
      </Read>
    </>
  );
}

interface Shown {
  report: Report;
  metric: Metric;
  period: string;
}

function Chart({ report, metric, period }: Shown) {
  const palette = usePalette();

  const [stamp, setStamp] = useState<number>();
  const { series, totals } = report;
  const index = series.findIndex((p) => p.start_ms === stamp);
  const selected = series[index];
  const field = fields[metric];
  const peak = Math.max(1, ...series.map((p) => p.counts[field]));
  const color = metric === "Server errors" ? palette.tone.bad : palette.accent;
  const format = (ms: number) =>
    new Date(ms).toLocaleString([], {
      month: "short",
      day: "numeric",
      timeZone: "UTC",
      ...(report.bucket_ms < 86400000 ? { hour: "numeric" } : {}),
    });
  const label =
    selected === undefined
      ? `${metric} in the last ${period}`
      : `${metric}, ${format(selected.start_ms)} UTC`;
  const count = (selected?.counts ?? totals)[field].toLocaleString();
  const move = (next: number) => {
    setStamp(series[next]?.start_ms);
  };
  return (
    <View style={styles.chart}>
      <View style={styles.axis}>
        <Text style={[styles.count, { color: palette.ink }]}>{count}</Text>
        <Text style={[styles.label, { color: palette.muted }]}>{label}</Text>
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

function ReportView({ onMetric, ...view }: Shown & { onMetric: (metric: Metric) => void }) {
  const { report, metric } = view;
  const { totals, routes } = report;
  return (
    <>
      {report.counting ? null : (
        <Section>
          <Row title="Counting is off" detail="These are requests from before it was turned off." />
        </Section>
      )}
      <Section footer="Choose a total to chart it, or a bar to see one period.">
        <Chart {...view} />
        {metrics.map((name) => (
          <Row
            key={name}
            title={name}
            selected={name === metric}
            value={totals[fields[name]].toLocaleString()}
            {...(name === "Server errors" && totals.server_errors > 0
              ? { tone: "bad" as const }
              : {})}
            onPress={() => {
              onMetric(name);
            }}
          />
        ))}
        <Row title="Client errors" value={totals.client_errors.toLocaleString()} />
        {typeof totals.mean_duration_ms === "number" ? (
          <Row title="Mean response" value={`${totals.mean_duration_ms.toFixed(1)} ms`} />
        ) : null}
        <Row title="Sent" value={size(totals.bytes_sent)} />
      </Section>
      {routes.length === 0 ? null : (
        <Section title="Routes">
          {routes.map(({ hostname, service, counts }) => (
            <Row
              key={hostname + service}
              title={hostname}
              detail={`${service}, ${counts.server_errors.toLocaleString()} server errors`}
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
  chart: { gap: 10, padding: 16 },
  count: { fontSize: 32, fontWeight: "700", fontVariant: ["tabular-nums"], letterSpacing: -1 },
  label: { fontSize: 14, flexShrink: 1 },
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

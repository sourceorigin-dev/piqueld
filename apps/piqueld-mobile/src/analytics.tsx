import { settle, type Schemas } from "@piqueld/client";
import { useState } from "react";
import { View, Text, StyleSheet } from "react-native";

import { Read } from "./browse.tsx";
import { stepName } from "./deploymentStatus.ts";
import type { Scope } from "./events.tsx";
import { daysIn, periods } from "./filters.tsx";
import { HeaderItems } from "./header.tsx";
import { sampleAnalytics } from "./sample.ts";
import { envelope, failure } from "./session.ts";
import { usePalette } from "./theme.ts";
import { duration } from "./time.ts";
import { Empty, Row, Section } from "./ui.tsx";

const choices = [...periods, "365 days"] as const;
type Report = Schemas["DeploymentAnalytics"];

export function Analytics({ profile, environment }: Pick<Scope, "profile" | "environment">) {
  const [period, setPeriod] = useState<(typeof choices)[number]>("30 days");
  const days = daysIn[period];
  return (
    <>
      <HeaderItems
        items={[
          {
            title: "Period",
            icon: "calendar",
            items: choices.map((title) => ({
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
        resource={`analytics/${environment?.id ?? ""}/${period}`}
        label="deployment analytics"
        interval={() => 60000}
        sample={() => sampleAnalytics(days, environment !== undefined)}
        load={async (client, signal) => {
          const until_ms = Date.now();
          const result = await settle(
            client.GET("/api/v1/analytics/deployments", {
              signal,
              params: {
                query: {
                  since_ms: until_ms - days * 86400000,
                  until_ms,
                  ...(environment === undefined ? {} : { environment_id: environment.id }),
                },
              },
            }),
          );
          if (!result.ok) throw failure(result.failure);
          const data = envelope(result.data);
          if (!Array.isArray(data?.actions) || !Array.isArray(data.failures))
            throw new Error("The dashboard returned invalid deployment analytics.");
          return data;
        }}
      >
        {(report) => <Summary report={report} period={period} />}
      </Read>
    </>
  );
}

function Summary({ report, period }: { report: Report; period: string }) {
  const palette = usePalette();
  const phases = report.actions.slice().sort((a, b) => b.mean_ms - a.mean_ms);
  const max = Math.max(phases[0]?.mean_ms ?? 0, 1);
  const other = report.deployments - report.succeeded - report.failed;
  return (
    <>
      {report.incomplete ? (
        <Section>
          <Row
            title="Partial history"
            detail={`Detailed records start ${new Date(Math.max(report.history_started_at_ms, report.pruned_through_ms ?? 0)).toLocaleDateString()}.`}
          />
        </Section>
      ) : null}
      {report.deployments === 0 ? (
        <Empty icon="chart.bar" title={`No deployments in the last ${period}`} />
      ) : (
        <Section>
          <View style={styles.summary} accessible>
            <Text style={[styles.total, { color: palette.ink }]}>
              {report.deployments.toLocaleString()}{" "}
              {report.deployments === 1 ? "deployment" : "deployments"} in {period}
            </Text>
            <View style={styles.track}>
              <View style={{ flex: report.succeeded, backgroundColor: palette.tone.ok }} />
              <View style={{ flex: report.failed, backgroundColor: palette.tone.bad }} />
              <View style={{ flex: other, backgroundColor: palette.line }} />
            </View>
            <View style={styles.labels}>
              <Text style={{ color: palette.tone.ok }}>
                {report.succeeded.toLocaleString()} succeeded
              </Text>
              <Text style={{ color: palette.tone.bad }}>
                {report.failed.toLocaleString()} failed
              </Text>
              {other > 0 ? (
                <Text style={{ color: palette.muted }}>{other.toLocaleString()} other</Text>
              ) : null}
            </View>
          </View>
        </Section>
      )}
      {phases.length === 0 ? null : (
        <Section title="Mean time per step">
          {phases.map((item) => (
            <View key={item.phase} style={styles.phase} accessible>
              <View style={styles.labels}>
                <Text style={[styles.name, { color: palette.ink }]}>{stepName(item.phase)}</Text>
                <Text style={{ color: palette.muted }}>{duration(item.mean_ms)}</Text>
              </View>
              <View style={styles.bar}>
                <View
                  style={{ backgroundColor: palette.accent, flex: item.mean_ms, borderRadius: 3 }}
                />
                <View style={{ flex: max - item.mean_ms }} />
              </View>
            </View>
          ))}
        </Section>
      )}
      <Section title="Attempts">
        {typeof report.mean_duration_ms === "number" ? (
          <Row title="Mean duration" value={duration(report.mean_duration_ms)} />
        ) : null}
        <Row title="Failed attempts" value={report.failed_attempts.toLocaleString()} />
        <Row title="Deployment retries" value={report.retry_attempts.toLocaleString()} />
        <Row title="Action retries" value={report.action_retries.toLocaleString()} />
      </Section>
      {report.failures.length === 0 ? null : (
        <Section title="Common failures">
          {report.failures.map((item) => (
            <Row key={item.code} title={item.code} value={item.count.toLocaleString()} tone="bad" />
          ))}
        </Section>
      )}
    </>
  );
}

const styles = StyleSheet.create({
  summary: { gap: 12, padding: 16 },
  total: { fontWeight: "700", fontSize: 22, letterSpacing: -0.6 },
  track: { flexDirection: "row", height: 12, borderRadius: 6, overflow: "hidden" },
  labels: {
    flexDirection: "row",
    alignItems: "baseline",
    justifyContent: "space-between",
    gap: 6,
    flexWrap: "wrap",
  },
  name: { fontSize: 16, fontWeight: "500", flexShrink: 1 },
  phase: { gap: 8, paddingHorizontal: 16, paddingVertical: 12 },
  bar: { height: 5, flexDirection: "row" },
});

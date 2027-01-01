import { router } from "expo-router";
import { StyleSheet, Text, View } from "react-native";

import { Read } from "./browse.tsx";
import { attempts, type Detail, type Step } from "./deployments.ts";
import { failureSummary, outcome, stepName } from "./deploymentStatus.ts";
import type { ViewProfile } from "./profileScreen.tsx";
import { usePalette } from "./theme.ts";
import { Entry, Icon, Row, Section, symbols } from "./ui.tsx";

function Line({ step, last }: { step: Step; last: boolean }) {
  const palette = usePalette();
  const status = outcome(step.state);
  const { started_at_ms: start, finished_at_ms: end } = step;
  const duration =
    typeof start === "number" && typeof end === "number" && end >= start
      ? `${((end - start) / 1000).toFixed(1)}s`
      : null;
  const detail = [
    step.resource,
    duration,
    step.slow === true ? "Taking longer than expected" : null,
    typeof step.retries === "number" && step.retries > 0
      ? `Retries: ${String(step.retries)}`
      : null,
    step.state === "running" && typeof step.wait_reason === "string"
      ? `Waiting for ${step.wait_reason.replaceAll("_", " ")}`
      : null,
  ]
    .filter(Boolean)
    .join(" • ");
  return (
    <View style={styles.line} accessible>
      <View style={styles.rail}>
        <Icon name={symbols[status.tone]} tone={status.tone} size={16} />
        {last ? null : <View style={[styles.connector, { backgroundColor: palette.line }]} />}
      </View>
      <View style={styles.body}>
        <View style={styles.header}>
          <Text style={[styles.name, { color: palette.ink }]}>{stepName(step.phase)}</Text>
          <Text style={[styles.result, { color: palette.tone[status.tone] }]}>{status.label}</Text>
        </View>
        {detail === "" ? null : (
          <Text style={[styles.detail, { color: palette.muted }]}>{detail}</Text>
        )}
      </View>
    </View>
  );
}

export function Timeline({ profile, detail }: { profile: ViewProfile; detail: Detail }) {
  const { operation, steps } = detail;
  function showEvents(attempt?: number) {
    router.push({
      pathname: "/profiles/[profile]/activity",
      params: {
        profile: profile.id,
        operation: operation.id,
        ...(attempt === undefined ? {} : { attempt: String(attempt) }),
      },
    });
  }
  return (
    <>
      <Section title="Steps" plain>
        {steps === undefined ? (
          <Row title="Step history unavailable" />
        ) : steps.length === 0 ? (
          <Row title="No steps recorded" />
        ) : (
          <View style={styles.steps}>
            {steps.map((step, i) => (
              <Line key={i} step={step} last={i === steps.length - 1} />
            ))}
          </View>
        )}
      </Section>
      <Section>
        <Row
          title="Deployment events"
          detail="All attempts and diagnostics"
          icon="list.bullet.rectangle"
          onPress={() => {
            showEvents();
          }}
        />
      </Section>
      {operation.attempt > 1 ? (
        <Read
          profile={profile}
          label="previous attempts"
          resource={`attempts/${operation.id}/${String(operation.attempt)}`}
          load={(client, signal) => attempts(client, signal, operation)}
          sample={() => [{ ...operation, attempt: 1, updated_at_ms: operation.created_at_ms }]}
        >
          {(items) => (
            <Section title="Previous attempts" plain>
              {items.length === 0 ? <Row title="No earlier attempts retained" /> : null}
              {items.map((item) => {
                const status = outcome(item.state);
                return (
                  <Entry
                    key={item.attempt}
                    subject={`Attempt ${String(item.attempt)}`}
                    title={status.label}
                    tone={status.tone}
                    time={item.updated_at_ms}
                    hint="Shows events for this attempt"
                    onPress={() => {
                      showEvents(item.attempt);
                    }}
                    {...(item.state === "failed" ? { detail: failureSummary(item) } : {})}
                  />
                );
              })}
            </Section>
          )}
        </Read>
      ) : null}
    </>
  );
}

const styles = StyleSheet.create({
  steps: { paddingTop: 8, paddingHorizontal: 3 },
  line: { flexDirection: "row", gap: 10 },
  rail: { alignItems: "center" },
  connector: { width: 1, flex: 1, minHeight: 12 },
  body: { flex: 1, paddingBottom: 16, gap: 3 },
  header: { flexDirection: "row", alignItems: "baseline", flexWrap: "wrap", columnGap: 8 },
  name: { fontSize: 16, fontWeight: "500", flexShrink: 1 },
  result: { fontSize: 14, marginLeft: "auto" },
  detail: { fontSize: 14, fontVariant: ["tabular-nums"] },
});

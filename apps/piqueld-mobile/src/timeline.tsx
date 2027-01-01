import { router } from "expo-router";
import { StyleSheet, Text, View } from "react-native";

import { Read } from "./browse.tsx";
import { attempts, type Detail, type Step } from "./deployments.ts";
import { failureSummary, outcome, stepName } from "./deploymentStatus.ts";
import type { ViewProfile } from "./profileScreen.tsx";
import { usePalette } from "./theme.ts";
import { duration } from "./time.ts";
import { Entry, Glyph, Row, Section } from "./ui.tsx";

function Line({ step, last }: { step: Step; last: boolean }) {
  const palette = usePalette();
  const status = outcome(step.state);
  const { started_at_ms: start, finished_at_ms: end, retries, slow, wait_reason: wait } = step;
  const notes = [
    step.resource,
    typeof retries === "number" && retries > 0
      ? `retried ${String(retries)} ${retries === 1 ? "time" : "times"}`
      : null,
    step.state === "running" && typeof wait === "string"
      ? `waiting for ${wait.replaceAll("_", " ")}`
      : null,
    slow === true ? "taking longer than usual" : null,
  ]
    .filter(Boolean)
    .join(", ");
  const took =
    typeof start === "number" && typeof end === "number" && end >= start
      ? duration(end - start)
      : undefined;
  return (
    <View
      style={styles.line}
      accessible
      accessibilityLabel={[stepName(step.phase), status.label, took, notes]
        .filter(Boolean)
        .join(", ")}
    >
      <View style={styles.rail}>
        <View style={styles.mark}>
          <Glyph tone={status.tone} size={11} />
        </View>
        {last ? null : <View style={[styles.connector, { backgroundColor: palette.line }]} />}
      </View>
      <View style={styles.body}>
        <View style={styles.header}>
          <Text style={[styles.name, { color: palette.ink }]}>{stepName(step.phase)}</Text>
          <Text
            style={[
              styles.result,
              { color: palette.tone[status.tone === "ok" ? "muted" : status.tone] },
            ]}
          >
            {status.tone === "ok" ? (took ?? status.label) : status.label}
          </Text>
        </View>
        {notes === "" ? null : (
          <Text style={[styles.detail, { color: palette.muted }]}>{notes}</Text>
        )}
      </View>
    </View>
  );
}

/** What a deployment did, in order, each step with its result and how long it took. */
export function Timeline({ steps }: { steps: Step[] | undefined }) {
  return (
    <Section title="Steps">
      {steps === undefined ? (
        <Row title="Step history unavailable" />
      ) : steps.length === 0 ? (
        <Row title="No steps yet" />
      ) : (
        <View style={styles.steps}>
          {steps.map((step, i) => (
            <Line key={i} step={step} last={i === steps.length - 1} />
          ))}
        </View>
      )}
    </Section>
  );
}

/** The attempts before this one, each with its events. Nothing for a first attempt. */
export function Attempts({
  profile,
  operation,
}: {
  profile: ViewProfile;
  operation: Detail["operation"];
}) {
  if (operation.attempt <= 1) return null;
  return (
    <Read
      profile={profile}
      label="earlier attempts"
      resource={`attempts/${operation.id}/${String(operation.attempt)}`}
      load={(client, signal) => attempts(client, signal, operation)}
      sample={() => [{ ...operation, attempt: 1, updated_at_ms: operation.created_at_ms }]}
    >
      {(items) =>
        items.length === 0 ? null : (
          <Section title="Earlier attempts">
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
                    router.push({
                      pathname: "/profiles/[profile]/activity",
                      params: {
                        profile: profile.id,
                        operation: operation.id,
                        attempt: String(item.attempt),
                      },
                    });
                  }}
                  {...(item.state === "failed" ? { detail: failureSummary(item) } : {})}
                />
              );
            })}
          </Section>
        )
      }
    </Read>
  );
}

const styles = StyleSheet.create({
  steps: { paddingTop: 16, paddingHorizontal: 16 },
  line: { flexDirection: "row", gap: 12 },
  rail: { alignItems: "center", width: 12 },
  mark: { height: 20, justifyContent: "center" },
  connector: { width: 2, flex: 1, borderRadius: 1, marginVertical: 2 },
  body: { flex: 1, paddingBottom: 18, gap: 2 },
  header: { flexDirection: "row", alignItems: "baseline", flexWrap: "wrap", columnGap: 8 },
  name: { fontSize: 16, lineHeight: 20, fontWeight: "500", flexShrink: 1 },
  result: { fontSize: 15, marginLeft: "auto", fontVariant: ["tabular-nums"] },
  detail: { fontSize: 14, lineHeight: 19 },
});

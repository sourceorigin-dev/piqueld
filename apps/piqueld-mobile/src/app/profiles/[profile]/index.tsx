/**
 * A profile's overview: whether anything needs attention, what is changing,
 * and the installation's size, from the daemon's `GET /api/v1/overview`.
 */

import { Stack, router } from "expo-router";
import { StyleSheet, Text, View } from "react-native";

import { useRouteProfile } from "../../../profiles.ts";
import { operationLabel, problemStatus } from "../../../status.ts";
import { usePalette } from "../../../theme.ts";
import { MissingProfile, Row, Screen, Section } from "../../../ui.tsx";

export default function Overview() {
  const profile = useRouteProfile();
  if (profile === undefined) return <MissingProfile />;
  const { overview } = profile;
  const healthy = overview.healthy_replicas ?? undefined;
  const desired = overview.desired_replicas ?? undefined;
  return (
    <Screen>
      <Stack.Screen options={{ title: profile.name }} />
      <Headline problems={overview.problem_count} asOf={overview.as_of_ms} />
      {overview.problems.length === 0 ? null : (
        <Section title="Needs attention">
          {overview.problems.map((problem) => (
            <Row
              key={`${problem.environment_id}-${problem.kind}`}
              title={`${problem.application}, ${problem.environment}`}
              detail={problem.reason}
              value={problemStatus[problem.kind].label}
              tone={problemStatus[problem.kind].tone}
            />
          ))}
        </Section>
      )}
      {overview.active.length === 0 ? null : (
        <Section title="In progress">
          {overview.active.map((change) => (
            <Row
              key={change.operation_id}
              title={`${change.application}, ${change.environment}`}
              detail={`Generation ${String(change.target_generation)}`}
              value={operationLabel[change.kind]}
              tone="pending"
            />
          ))}
        </Section>
      )}
      <Section title="Installation">
        <Row
          title="Applications"
          value={String(overview.applications)}
          hint="Lists the applications"
          onPress={() => {
            router.push({
              pathname: "/profiles/[profile]/applications",
              params: { profile: profile.id },
            });
          }}
        />
        <Row title="Environments" value={String(overview.environments)} />
        <Row title="Previews" value={String(overview.previews)} />
        {healthy === undefined || desired === undefined ? null : (
          <Row
            title="Healthy replicas"
            value={`${String(healthy)} of ${String(desired)}`}
            tone={healthy < desired ? "warn" : "ok"}
          />
        )}
      </Section>
    </Screen>
  );
}

/** How far the headline, already large, grows with the system text size. */
const HEADLINE_MAX_SCALE = 1.5;

/** The overview's first line: whether anything needs attention, and when it was read. */
function Headline({ problems, asOf }: { problems: number; asOf: number }) {
  const palette = usePalette();
  const tone = problems === 0 ? "ok" : "bad";
  const headline =
    problems === 0
      ? "Everything is running"
      : `${String(problems)} ${problems === 1 ? "problem needs" : "problems need"} attention`;
  const time = new Date(asOf).toLocaleTimeString([], { hour: "2-digit", minute: "2-digit" });
  return (
    <View accessible accessibilityRole="summary" style={styles.headline}>
      <View style={[styles.bar, { backgroundColor: palette.tone[tone] }]} />
      <View style={styles.headlineText}>
        <Text
          maxFontSizeMultiplier={HEADLINE_MAX_SCALE}
          style={[styles.title, { color: palette.ink }]}
        >
          {headline}
        </Text>
        <Text style={[styles.time, { color: palette.muted }]}>Updated at {time}</Text>
      </View>
    </View>
  );
}

const styles = StyleSheet.create({
  headline: {
    flexDirection: "row",
    gap: 14,
    paddingHorizontal: 4,
  },
  bar: {
    width: 4,
    borderRadius: 2,
  },
  headlineText: {
    flex: 1,
    gap: 4,
    paddingVertical: 2,
  },
  title: {
    fontSize: 26,
    fontWeight: "700",
    letterSpacing: -0.4,
  },
  time: {
    fontSize: 15,
  },
});

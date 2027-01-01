import { router } from "expo-router";
import { Pressable, StyleSheet, Text, View } from "react-native";

import { running } from "./deploymentStatus.ts";
import type { ViewProfile } from "./profileScreen.tsx";
import { needsAttention } from "./status.ts";
import { brand, type Tone } from "./theme.ts";
import { Glyph } from "./ui.tsx";

/** How many applications the map draws before it points at the list. */
const SHOWN = 8;
/** The most environments drawn per application. */
const CELLS = 6;

/** Worst first, so what needs someone is on top. */
const rank: Record<Tone, number> = { bad: 0, warn: 1, pending: 2, ok: 3, muted: 4 };

function plural(count: number, noun: string) {
  return `${String(count)} ${noun}${count === 1 ? "" : "s"}`;
}

/** What the whole installation is doing, in one sentence. */
function summary(tones: readonly Tone[], failing: number) {
  if (tones.length === 0) return "Nothing deployed yet";
  if (failing > 0) return `${String(failing)} ${failing === 1 ? "needs" : "need"} attention`;
  const changing = tones.filter((tone) => tone === "pending").length;
  if (changing > 0) return `Deploying ${plural(changing, "environment")}`;
  return tones.every((tone) => tone === "muted")
    ? "Everything is stopped"
    : "Everything is running";
}

/**
 * Every application as a row of cells, one per environment, marked with its
 * status. It leads Home, and a row opens its application.
 */
export function Fleet({
  profile,
  replicas,
}: {
  profile: ViewProfile;
  replicas?: string | undefined;
}) {
  const rows = profile.applications
    .map((app) => {
      const cells = app.environments
        .map((env) => ({ id: env.id, name: env.name, ...running(env) }))
        .sort((a, b) => rank[a.tone] - rank[b.tone]);
      return { app, cells, worst: Math.min(4, ...cells.map(({ tone }) => rank[tone])) };
    })
    .sort((a, b) =>
      a.worst === b.worst ? a.app.name.localeCompare(b.app.name) : a.worst - b.worst,
    );
  const cells = rows.flatMap((row) => row.cells);
  const hidden = rows.length - SHOWN;
  return (
    <View style={styles.card}>
      <View accessible accessibilityRole="summary" style={styles.summary}>
        <Text maxFontSizeMultiplier={1.4} style={styles.title}>
          {summary(
            cells.map(({ tone }) => tone),
            cells.filter(needsAttention).length,
          )}
        </Text>
        {replicas === undefined ? null : <Text style={styles.detail}>{replicas}</Text>}
      </View>
      {rows.slice(0, SHOWN).map((row) => (
        <Pressable
          key={row.app.id}
          accessibilityRole="button"
          accessibilityLabel={[
            row.app.name,
            ...row.cells.map(({ name, label }) => `${name} ${label}`),
          ].join(", ")}
          accessibilityHint="Opens this application"
          onPress={() => {
            router.push({
              pathname: "/profiles/[profile]/applications/[application]",
              params: { profile: profile.id, application: row.app.id },
            });
          }}
          style={({ pressed }) => [styles.row, pressed && styles.pressed]}
        >
          <Text numberOfLines={1} style={styles.name}>
            {row.app.name}
          </Text>
          <View style={styles.cells}>
            {row.cells.slice(0, CELLS).map(({ id, tone }) => (
              <View key={id} style={[styles.cell, { backgroundColor: `${brand.tone[tone]}2b` }]}>
                <Glyph tone={tone} color={brand.tone[tone]} size={11} />
              </View>
            ))}
            {row.cells.length > CELLS ? (
              <Text style={styles.more}>+{row.cells.length - CELLS}</Text>
            ) : null}
          </View>
        </Pressable>
      ))}
      {hidden > 0 ? (
        <Text style={[styles.detail, styles.rest]}>
          {plural(hidden, "more application")} under Apps
        </Text>
      ) : null}
    </View>
  );
}

const styles = StyleSheet.create({
  card: {
    backgroundColor: brand.ground,
    borderRadius: 28,
    borderCurve: "continuous",
    paddingVertical: 10,
    overflow: "hidden",
  },
  summary: { paddingHorizontal: 20, paddingTop: 12, paddingBottom: 12, gap: 5 },
  title: { color: brand.ink, fontSize: 26, fontWeight: "700", letterSpacing: -0.6 },
  detail: { color: brand.muted, fontSize: 15, lineHeight: 20 },
  row: {
    flexDirection: "row",
    alignItems: "center",
    justifyContent: "space-between",
    gap: 16,
    minHeight: 44,
    paddingHorizontal: 20,
  },
  pressed: { backgroundColor: "rgba(255, 255, 255, 0.07)" },
  name: { color: brand.ink, fontSize: 17, flexShrink: 1 },
  cells: { flexDirection: "row", alignItems: "center", gap: 5 },
  cell: {
    width: 30,
    height: 30,
    borderRadius: 9,
    borderCurve: "continuous",
    alignItems: "center",
    justifyContent: "center",
  },
  more: { color: brand.muted, fontSize: 14, fontVariant: ["tabular-nums"], paddingLeft: 3 },
  rest: { paddingHorizontal: 20, paddingVertical: 10 },
});

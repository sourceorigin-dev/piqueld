import { StyleSheet, Text, View } from "react-native";

import type { Group } from "./releaseNotes.ts";
import { mono, usePalette } from "./theme.ts";
import { Section } from "./ui.tsx";

/** One section of a build's release notes, a row for each change. */
export function Changes({ title, changes, footer }: Omit<Group, "breaking"> & { footer?: string }) {
  const palette = usePalette();
  return (
    <Section title={title} {...(footer === undefined ? {} : { footer })}>
      {changes.map(({ lead, parts }, i) => (
        <View key={i} style={styles.change}>
          {lead === undefined ? null : (
            <Text style={[styles.lead, { color: palette.ink }]}>{lead}</Text>
          )}
          {parts.map(({ text, code }, part) =>
            code ? (
              <View key={part} style={[styles.block, { backgroundColor: palette.pressed }]}>
                <Text selectable style={[styles.code, { color: palette.ink }]}>
                  {text}
                </Text>
              </View>
            ) : (
              <Text
                key={part}
                style={[styles.text, { color: lead === undefined ? palette.ink : palette.muted }]}
              >
                {text}
              </Text>
            ),
          )}
        </View>
      ))}
    </Section>
  );
}

const styles = StyleSheet.create({
  change: { paddingHorizontal: 16, paddingVertical: 13, gap: 8 },
  lead: { fontSize: 16, fontWeight: "600", marginBottom: -5 },
  text: { fontSize: 15, lineHeight: 21 },
  block: {
    borderRadius: 12,
    borderCurve: "continuous",
    paddingHorizontal: 12,
    paddingVertical: 10,
  },
  code: { fontFamily: mono, fontSize: 12.5, lineHeight: 18 },
});

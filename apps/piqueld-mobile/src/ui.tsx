/**
 * The building blocks of the app's screens: a scrolling screen under the
 * native header, grouped sections, and rows. Text follows the system's text
 * size, and a row puts its value on a line of its own once text is large.
 */

import { Children, Fragment, type ReactNode } from "react";
import {
  Platform,
  Pressable,
  ScrollView,
  StyleSheet,
  Text,
  View,
  useWindowDimensions,
} from "react-native";
import { router } from "expo-router";
import { useSafeAreaInsets } from "react-native-safe-area-context";

import { usePalette, type Tone } from "./theme.ts";

/** From this text size on, a row puts its value on a line of its own. */
const STACKED_FONT_SCALE = 1.35;

/**
 * A screen's scrolling content. On iOS, the native header's large title
 * collapses as it scrolls, and the system insets it from the header and home
 * indicator; on Android, it is inset from the edge-to-edge system bars.
 */
export function Screen({ children }: { children: ReactNode }) {
  const palette = usePalette();
  const insets = useSafeAreaInsets();
  return (
    <ScrollView
      contentInsetAdjustmentBehavior="automatic"
      style={{ backgroundColor: palette.page }}
      contentContainerStyle={[
        styles.screen,
        {
          paddingLeft: insets.left + 16,
          paddingRight: insets.right + 16,
          paddingBottom: (Platform.OS === "android" ? insets.bottom : 0) + 32,
        },
      ]}
    >
      {children}
    </ScrollView>
  );
}

/** A group of rows, with an optional heading above and note below. */
export function Section({
  title,
  footer,
  children,
}: {
  title?: string;
  footer?: string;
  children: ReactNode;
}) {
  const palette = usePalette();
  const rows = Children.toArray(children);
  return (
    <View style={styles.section}>
      {title === undefined ? null : (
        <Text accessibilityRole="header" style={[styles.sectionTitle, { color: palette.muted }]}>
          {title}
        </Text>
      )}
      {rows.length === 0 ? null : (
        <View style={[styles.group, { backgroundColor: palette.surface }]}>
          {rows.map((row, index) => (
            <Fragment key={index}>
              {index === 0 ? null : (
                <View style={[styles.separator, { backgroundColor: palette.line }]} />
              )}
              {row}
            </Fragment>
          ))}
        </View>
      )}
      {footer === undefined ? null : (
        <Text style={[styles.footer, { color: palette.muted }]}>{footer}</Text>
      )}
    </View>
  );
}

/** What a row shows, and what tapping it does. */
export interface RowProps {
  /** The row's main text. */
  title: string;
  /** A line under the title. */
  detail?: string;
  /** A short value at the row's end, such as a count or a status. */
  value?: string;
  /** The value's tone; `muted` by default. */
  tone?: Tone;
  /** Opens what the row names; the row shows a chevron when set. */
  onPress?: () => void;
  /** What tapping does, for screen readers, such as "Opens the overview". */
  hint?: string;
}

/**
 * A row of a section. A screen reader reads it as one element: its title,
 * detail and value, and, when it opens something, as a button with `hint`.
 */
export function Row({ title, detail, value, tone = "muted", onPress, hint }: RowProps) {
  const palette = usePalette();
  const stacked = useWindowDimensions().fontScale >= STACKED_FONT_SCALE;
  const label = [title, detail, value].filter((part) => part !== undefined).join(", ");
  const content = (
    <>
      <View style={styles.rowBody}>
        <View style={[styles.rowLine, stacked && styles.rowLineStacked]}>
          <Text style={[styles.title, { color: palette.ink }]}>{title}</Text>
          {value === undefined ? null : (
            <Text
              style={[styles.value, stacked && styles.valueStacked, { color: palette.tone[tone] }]}
            >
              {value}
            </Text>
          )}
        </View>
        {detail === undefined ? null : (
          <Text style={[styles.detail, { color: palette.muted }]}>{detail}</Text>
        )}
      </View>
      {onPress === undefined ? null : <Chevron />}
    </>
  );
  if (onPress === undefined) {
    return (
      <View accessible accessibilityLabel={label} style={styles.row}>
        {content}
      </View>
    );
  }
  return (
    <Pressable
      accessibilityRole="button"
      accessibilityLabel={label}
      {...(hint === undefined ? {} : { accessibilityHint: hint })}
      android_ripple={{ color: palette.line as string }}
      onPress={onPress}
      style={({ pressed }) => [
        styles.row,
        Platform.OS === "ios" && pressed ? { backgroundColor: palette.line } : null,
      ]}
    >
      {content}
    </Pressable>
  );
}

/** The chevron of a row that opens another screen. */
function Chevron() {
  const palette = usePalette();
  return (
    <View
      accessibilityElementsHidden
      importantForAccessibility="no-hide-descendants"
      style={[styles.chevron, { borderColor: palette.muted }]}
    />
  );
}

const styles = StyleSheet.create({
  screen: {
    paddingTop: 16,
    gap: 28,
  },
  section: {
    gap: 8,
  },
  sectionTitle: {
    fontSize: 15,
    fontWeight: "600",
    paddingHorizontal: 4,
  },
  group: {
    borderRadius: Platform.select({ ios: 12, default: 20 }),
    overflow: "hidden",
  },
  separator: {
    height: StyleSheet.hairlineWidth,
    marginLeft: 16,
  },
  footer: {
    fontSize: 13,
    lineHeight: 18,
    paddingHorizontal: 4,
  },
  row: {
    flexDirection: "row",
    alignItems: "center",
    minHeight: 48,
    paddingVertical: 12,
    paddingLeft: 16,
    paddingRight: 14,
    gap: 12,
  },
  rowBody: {
    flex: 1,
    gap: 2,
  },
  rowLine: {
    flexDirection: "row",
    alignItems: "baseline",
    gap: 12,
  },
  rowLineStacked: {
    flexDirection: "column",
    alignItems: "flex-start",
    gap: 2,
  },
  title: {
    flexShrink: 1,
    fontSize: Platform.select({ ios: 17, default: 16 }),
  },
  detail: {
    fontSize: Platform.select({ ios: 15, default: 14 }),
  },
  value: {
    marginLeft: "auto",
    fontSize: Platform.select({ ios: 17, default: 16 }),
    fontVariant: ["tabular-nums"],
    textAlign: "right",
  },
  valueStacked: {
    marginLeft: 0,
    textAlign: "left",
  },
  chevron: {
    width: 8,
    height: 8,
    borderTopWidth: 2,
    borderRightWidth: 2,
    transform: [{ rotate: "45deg" }],
    marginRight: 2,
  },
});

/** What a profile's screens show once the profile no longer exists. */
export function MissingProfile() {
  return (
    <Screen>
      <Section footer="This profile no longer exists on this device.">
        <Row
          title="Back to profiles"
          hint="Shows the installations you can open"
          onPress={() => {
            router.dismissTo("/");
          }}
        />
      </Section>
    </Screen>
  );
}

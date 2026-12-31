/**
 * The building blocks of the app's screens: a scrolling screen under the
 * native header, grouped sections, and rows. Text follows the system's text
 * size, and a row puts its value on a line of its own once text is large.
 */

import { Children, Fragment, type ReactNode } from "react";
import {
  ActivityIndicator,
  Pressable,
  ScrollView,
  StyleSheet,
  Text,
  TextInput,
  View,
  useWindowDimensions,
  type ScrollViewProps,
  type TextInputProps,
} from "react-native";
import { router } from "expo-router";
import { useSafeAreaInsets } from "react-native-safe-area-context";

import { usePalette, type Tone } from "./theme.ts";

/** The time of day `ms`, in Unix milliseconds, as hours and minutes in the system's format. */
export function clock(ms: number): string {
  return new Date(ms).toLocaleTimeString([], { hour: "2-digit", minute: "2-digit" });
}

/** From this text size on, a row puts its value on a line of its own. */
const STACKED_FONT_SCALE = 1.35;

/**
 * A screen's scrolling content, inset from the native header, the display's
 * cutouts, the system bars and the keyboard. On iOS, scrolling it collapses
 * the header's large title. A tap on a button works while the keyboard is up.
 */
export function Screen({
  children,
  refreshControl,
}: {
  children: ReactNode;
  refreshControl?: ScrollViewProps["refreshControl"];
}) {
  const palette = usePalette();
  const insets = useSafeAreaInsets();
  return (
    <ScrollView
      refreshControl={refreshControl}
      contentInsetAdjustmentBehavior="automatic"
      automaticallyAdjustKeyboardInsets
      keyboardShouldPersistTaps="handled"
      style={{ backgroundColor: palette.page }}
      contentContainerStyle={[
        styles.screen,
        {
          paddingLeft: insets.left + 16,
          paddingRight: insets.right + 16,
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
  /** Shows a spinner at the row's end, for work in progress. */
  busy?: boolean;
}

/**
 * A row of a section. A screen reader reads it as one element: its title,
 * detail and value, and, when it opens something, as a button with `hint`.
 */
export function Row({ title, detail, value, tone = "muted", onPress, hint, busy }: RowProps) {
  const palette = usePalette();
  const { width, fontScale } = useWindowDimensions();
  const stacked = fontScale >= STACKED_FONT_SCALE || width / fontScale < 350;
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
      {busy === true ? <ActivityIndicator /> : null}
      {onPress === undefined ? null : <Chevron />}
    </>
  );
  if (onPress === undefined) {
    return (
      <View
        accessible
        accessibilityLabel={label}
        accessibilityState={{ busy: busy === true }}
        style={styles.row}
      >
        {content}
      </View>
    );
  }
  return (
    <Pressable
      accessibilityRole="button"
      accessibilityLabel={label}
      {...(hint === undefined ? {} : { accessibilityHint: hint })}
      onPress={onPress}
      style={({ pressed }) => [styles.row, pressed ? { backgroundColor: palette.line } : null]}
    >
      {content}
    </Pressable>
  );
}

/**
 * A row that acts, its title in the accent colour, or the `bad` tone when
 * `destructive`. A disabled button is dimmed and ignores taps.
 */
export function Button({
  title,
  onPress,
  hint,
  destructive = false,
  disabled = false,
}: {
  title: string;
  onPress: () => void;
  hint?: string;
  destructive?: boolean;
  disabled?: boolean;
}) {
  const palette = usePalette();
  return (
    <Pressable
      accessibilityRole="button"
      accessibilityState={{ disabled }}
      {...(hint === undefined ? {} : { accessibilityHint: hint })}
      disabled={disabled}
      onPress={onPress}
      style={({ pressed }) => [
        styles.row,
        pressed ? { backgroundColor: palette.line } : null,
        disabled ? styles.disabled : null,
      ]}
    >
      <Text style={[styles.title, { color: destructive ? palette.tone.bad : palette.accent }]}>
        {title}
      </Text>
    </Pressable>
  );
}

/** A row to type text in, named `label` for screen readers. */
export function Field({ label, ...input }: { label: string } & TextInputProps) {
  const palette = usePalette();
  return (
    <TextInput
      accessibilityLabel={label}
      placeholderTextColor={palette.muted}
      style={[styles.row, styles.title, styles.field, { color: palette.ink }]}
      {...input}
    />
  );
}

/** The most the system text size can multiply a headline's size by. */
const HEADLINE_MAX_SCALE = 1.5;

/**
 * A screen's first line, after a bar in `tone`: what stands out, such as
 * whether anything needs attention, and a line about it.
 */
export function Headline({ title, detail, tone }: { title: string; detail: string; tone: Tone }) {
  const palette = usePalette();
  return (
    <View accessible accessibilityRole="summary" style={styles.headline}>
      <View style={[styles.bar, { backgroundColor: palette.tone[tone] }]} />
      <View style={styles.headlineText}>
        <Text
          maxFontSizeMultiplier={HEADLINE_MAX_SCALE}
          style={[styles.headlineTitle, { color: palette.ink }]}
        >
          {title}
        </Text>
        <Text style={[styles.headlineDetail, { color: palette.muted }]}>{detail}</Text>
      </View>
    </View>
  );
}

/** The chevron of a row that opens another screen. */
function Chevron() {
  const palette = usePalette();
  return (
    <View accessibilityElementsHidden style={[styles.chevron, { borderColor: palette.muted }]} />
  );
}

const styles = StyleSheet.create({
  screen: {
    paddingTop: 16,
    paddingBottom: 32,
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
    borderRadius: 12,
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
    fontSize: 17,
  },
  detail: {
    fontSize: 15,
  },
  value: {
    marginLeft: "auto",
    fontSize: 17,
    fontVariant: ["tabular-nums"],
    textAlign: "right",
  },
  valueStacked: {
    marginLeft: 0,
    textAlign: "left",
  },
  disabled: {
    opacity: 0.4,
  },
  field: {
    paddingRight: 16,
  },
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
  headlineTitle: {
    fontSize: 26,
    fontWeight: "700",
    letterSpacing: -0.4,
  },
  headlineDetail: {
    fontSize: 15,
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

/** What a profile's screens show when the route no longer names the selected profile. */
export function MissingProfile() {
  return (
    <Screen>
      <Section footer="Choose a profile to open on this device.">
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

/**
 * The building blocks of the app's screens: a scrolling screen under the
 * native header, grouped sections, and rows. Text follows the system's text
 * size, and a row puts its value on a line of its own once text is large.
 */

import { Host, Image, type ImageProps } from "@expo/ui/swift-ui";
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
 * cutouts, the system bars and the keyboard. A tap on a button works while the keyboard is up.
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
      keyboardDismissMode="interactive"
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
  plain = false,
  children,
}: {
  title?: string;
  footer?: string;
  plain?: boolean;
  children: ReactNode;
}) {
  const palette = usePalette();
  const rows = Children.toArray(children);
  return (
    <View style={styles.section}>
      {title === undefined ? null : (
        <Text accessibilityRole="header" style={[styles.sectionTitle, { color: palette.ink }]}>
          {title}
        </Text>
      )}
      {rows.length === 0 ? null : (
        <View style={[!plain && styles.group, !plain && { backgroundColor: palette.surface }]}>
          {rows.map((row, index) => (
            <Fragment key={index}>
              {index === 0 ? null : (
                <View
                  style={[
                    styles.separator,
                    { backgroundColor: palette.line, marginLeft: plain ? 0 : 16 },
                  ]}
                />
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

type IconName = NonNullable<ImageProps["systemName"]>;

export function Icon({ name, tone, size = 18 }: { name: IconName; tone?: Tone; size?: number }) {
  const palette = usePalette();
  const width = size + 8;
  return (
    <View accessibilityElementsHidden pointerEvents="none">
      <Host style={{ width, height: width }} alignment="center">
        <Image
          systemName={name}
          size={size}
          color={tone === undefined ? palette.accent : palette.tone[tone]}
        />
      </Host>
    </View>
  );
}

export function Account({
  username,
  origin,
  onPress,
}: {
  username: string;
  origin: string;
  onPress: () => void;
}) {
  const palette = usePalette();
  return (
    <Pressable
      accessibilityRole="button"
      accessibilityHint="Rename, sign out or remove this profile"
      onPress={onPress}
      style={({ pressed }) => [styles.account, pressed && { opacity: 0.6 }]}
    >
      <Icon name="person.crop.circle" size={18} tone="muted" />
      <Text style={{ flex: 1, color: palette.muted, fontSize: 14 }}>
        <Text style={{ fontWeight: "600", color: palette.ink }}>{username}</Text> · {origin}
      </Text>
      <Text style={{ fontSize: 14, fontWeight: "500", color: palette.accent }}>Manage</Text>
    </Pressable>
  );
}

export const symbols: Record<Tone, IconName> = {
  ok: "checkmark.circle.fill",
  bad: "xmark.circle.fill",
  warn: "exclamationmark.triangle.fill",
  pending: "clock.fill",
  muted: "info.circle",
};

/** What a row shows, and what tapping it does. */
export interface RowProps {
  /** The row's main text. */
  title: string;
  icon?: IconName;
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
  expanded?: boolean;
}

/**
 * A row of a section. A screen reader reads it as one element: its title,
 * detail and value, and, when it opens something, as a button with `hint`.
 */
export function Row({
  expanded,
  title,
  icon,
  detail,
  value,
  tone = "muted",
  onPress,
  hint,
  busy,
}: RowProps) {
  const palette = usePalette();
  const { width, fontScale } = useWindowDimensions();
  const stacked = fontScale >= STACKED_FONT_SCALE || width / fontScale < 350;
  const label = [title, detail, value].filter((part) => part !== undefined).join(", ");
  const content = (
    <>
      {icon === undefined ? null : <Icon name={icon} />}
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
      {onPress === undefined ? null : expanded === undefined ? (
        <Chevron />
      ) : (
        <Icon name={expanded ? "chevron.up" : "chevron.down"} tone="muted" size={13} />
      )}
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
      {...(expanded === undefined ? {} : { accessibilityState: { expanded } })}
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
  primary = false,
  destructive = false,
  disabled = false,
}: {
  title: string;
  onPress: () => void;
  hint?: string;
  primary?: boolean;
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
        primary && { backgroundColor: palette.ink, justifyContent: "center" },
        pressed && { opacity: 0.65 },
        disabled ? styles.disabled : null,
      ]}
    >
      <Text
        style={[
          styles.title,
          { color: primary ? palette.page : destructive ? palette.tone.bad : palette.accent },
        ]}
      >
        {title}
      </Text>
    </Pressable>
  );
}

/** Placeholder rows where `label` will appear. */
export function Loading({ label }: { label: string }) {
  const palette = usePalette();
  return (
    <View
      accessible
      accessibilityRole="progressbar"
      accessibilityLabel={`Loading ${label}`}
      style={[styles.group, { backgroundColor: palette.surface }]}
    >
      {(["45%", "60%", "35%"] as const).map((width) => (
        <View key={width} style={styles.row}>
          <View style={[styles.placeholder, { width, backgroundColor: palette.line }]} />
        </View>
      ))}
    </View>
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
 * A summary in `tone`, such as
 * whether anything needs attention, and a line about it.
 */
export function Headline({ title, detail, tone }: { title: string; detail: string; tone: Tone }) {
  const palette = usePalette();
  return (
    <View accessible accessibilityRole="summary" style={styles.headline}>
      <Icon name={symbols[tone]} tone={tone} size={26} />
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

/** An entry in a chronological list with its subject, outcome and context. */
export function Entry({
  subject,
  title,
  detail,
  tone,
  time,
  onPress,
  hint,
}: {
  subject: string;
  title: string;
  detail?: string;
  tone: Tone;
  time: number;
  onPress?: () => void;
  hint?: string;
}) {
  const palette = usePalette();
  const date = new Date(time);
  const stamp =
    date.toDateString() === new Date().toDateString()
      ? clock(time)
      : date.toLocaleDateString([], { month: "short", day: "numeric", year: "numeric" });
  return (
    <Pressable
      accessible
      accessibilityLabel={[subject, title, detail, date.toLocaleString()]
        .filter(Boolean)
        .join(", ")}
      {...(onPress === undefined
        ? {}
        : { accessibilityRole: "button", onPress, accessibilityHint: hint })}
      style={({ pressed }) => [
        styles.entry,
        pressed && onPress !== undefined && { backgroundColor: palette.surface },
      ]}
    >
      <Icon name={symbols[tone]} tone={tone} size={17} />
      <View style={styles.rowBody}>
        <View style={styles.byline}>
          <Text style={[styles.subject, { color: palette.ink }]}>{subject}</Text>
          <Text style={[styles.time, { color: palette.muted }]}>{stamp}</Text>
        </View>
        <Text style={[styles.detail, { color: palette.tone[tone], fontWeight: "600" }]}>
          {title}
        </Text>
        {detail === undefined ? null : (
          <Text style={[styles.detail, { color: palette.muted }]}>{detail}</Text>
        )}
      </View>
    </Pressable>
  );
}

const styles = StyleSheet.create({
  entry: { flexDirection: "row", gap: 9, paddingVertical: 12, paddingHorizontal: 2 },
  subject: { fontSize: 16, fontWeight: "600", flexShrink: 1 },
  byline: { flexDirection: "row", alignItems: "baseline", flexWrap: "wrap", columnGap: 8 },
  time: { marginLeft: "auto", fontVariant: ["tabular-nums"], fontSize: 13 },
  account: {
    flexDirection: "row",
    alignItems: "center",
    gap: 6,
    minHeight: 44,
    paddingHorizontal: 4,
  },
  screen: {
    paddingTop: 10,
    paddingBottom: 32,
    gap: 22,
  },
  section: {
    gap: 8,
  },
  sectionTitle: {
    fontSize: 19,
    fontWeight: "700",
    letterSpacing: -0.4,
    paddingHorizontal: 4,
  },
  group: {
    borderRadius: 12,
    overflow: "hidden",
  },
  separator: {
    height: StyleSheet.hairlineWidth,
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
  placeholder: { height: 12, borderRadius: 6 },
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
    fontSize: 16,
    fontWeight: "500",
  },
  detail: {
    fontSize: 14,
    lineHeight: 19,
  },
  value: {
    marginLeft: "auto",
    fontSize: 15,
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
    gap: 10,
    paddingHorizontal: 4,
  },

  headlineText: {
    flex: 1,
    gap: 4,
    paddingVertical: 2,
  },
  headlineTitle: {
    fontSize: 21,
    fontWeight: "700",
    letterSpacing: -0.4,
  },
  headlineDetail: {
    fontSize: 14,
    lineHeight: 19,
  },
  chevron: {
    width: 7,
    height: 7,
    opacity: 0.6,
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

export function size(bytes: number) {
  return bytes >= 1073741824
    ? `${(bytes / 1073741824).toFixed(1)} GiB`
    : `${(bytes / 1048576).toFixed(1)} MiB`;
}

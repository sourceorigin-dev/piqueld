/**
 * The building blocks of the app's screens: a scrolling screen under the
 * native header, grouped sections, and rows. Text follows the system's text
 * size, and a row puts its value on a line of its own once text is large.
 */

import { Host, Image, type ImageProps } from "@expo/ui/swift-ui";
import { Children, Fragment, useEffect, useRef, type ReactNode } from "react";
import {
  ActivityIndicator,
  Alert,
  Keyboard,
  Pressable,
  ScrollView,
  StyleSheet,
  Switch,
  Text,
  TextInput,
  View,
  useWindowDimensions,
  type ColorValue,
  type ScrollViewInstance,
  type ScrollViewProps,
  type TextInputProps,
} from "react-native";
import { router } from "expo-router";
import { useHeaderHeight } from "expo-router/react-navigation";
import { useSafeAreaInsets } from "react-native-safe-area-context";

import { mono, usePalette, type Tone } from "./theme.ts";
import { ago } from "./time.ts";

/** Report a rejected action started by an event handler. */
export function reportFailure(error: unknown) {
  Alert.alert(
    "Couldn’t complete the action",
    error instanceof Error ? error.message : String(error),
  );
}

/** From this text size on, a row puts its value on a line of its own. */
export const STACKED_FONT_SCALE = 1.35;

/** The widest a column of rows grows, so lines stay readable on an iPad. */
const COLUMN = 720;

/** The space at each side of a screen's content. */
export function useGutter() {
  const insets = useSafeAreaInsets();
  const { width } = useWindowDimensions();
  const spare = Math.max(0, (width - COLUMN) / 2);
  return {
    paddingLeft: Math.max(insets.left, spare) + 16,
    paddingRight: Math.max(insets.right, spare) + 16,
  };
}

/**
 * A screen's scrolling content, inset from the native header, the display's
 * cutouts, the system bars and the keyboard. It moves only as far as the
 * keyboard needs to show the focused field, and back once the keyboard hides.
 * A tap on a button works while the keyboard is up.
 */
export function Screen({
  children,
  refreshControl,
}: {
  children: ReactNode;
  refreshControl?: ScrollViewProps["refreshControl"] | undefined;
}) {
  const palette = usePalette();
  const gutter = useGutter();
  const view = useRef<ScrollViewInstance>(null);
  const top = useHeaderHeight();
  const { bottom } = useSafeAreaInsets();
  const seen = useRef({ offset: 0, height: 0, content: 0 });
  useEffect(() => {
    const hiding = Keyboard.addListener("keyboardWillHide", () => {
      const { offset, height, content } = seen.current;
      const end = Math.max(content - height + bottom, -top);
      if (offset > end) view.current?.scrollTo({ y: end });
    });
    return () => {
      hiding.remove();
    };
  }, [top, bottom]);
  return (
    <ScrollView
      ref={view}
      {...(refreshControl === undefined ? {} : { refreshControl })}
      contentInsetAdjustmentBehavior="automatic"
      automaticallyAdjustKeyboardInsets
      scrollToOverflowEnabled
      scrollEventThrottle={16}
      onScroll={({ nativeEvent }) => {
        seen.current.offset = nativeEvent.contentOffset.y;
      }}
      onLayout={({ nativeEvent }) => {
        seen.current.height = nativeEvent.layout.height;
      }}
      onContentSizeChange={(_, content) => {
        seen.current.content = content;
      }}
      keyboardDismissMode="interactive"
      keyboardShouldPersistTaps="handled"
      style={{ backgroundColor: palette.page }}
      contentContainerStyle={[styles.screen, gutter]}
    >
      {children}
    </ScrollView>
  );
}

/** A heading above a group, with an optional action at its end. */
export function Heading({ title, action }: { title: string; action?: ReactNode }) {
  const palette = usePalette();
  return (
    <View style={styles.heading}>
      <Text accessibilityRole="header" style={[styles.headingText, { color: palette.ink }]}>
        {title}
      </Text>
      {action}
    </View>
  );
}

/** A text button, such as "Show all" beside a heading. */
export function TextButton({ title, onPress }: { title: string; onPress: () => void }) {
  const palette = usePalette();
  return (
    <Pressable
      accessibilityRole="button"
      hitSlop={12}
      onPress={onPress}
      style={({ pressed }) => pressed && styles.dimmed}
    >
      <Text style={[styles.textButton, { color: palette.accent }]}>{title}</Text>
    </Pressable>
  );
}

/** A group of rows, with an optional heading above and note below. */
export function Section({
  title,
  action,
  footer,
  plain = false,
  children,
}: {
  title?: string;
  /** Something to press at the heading's end. */
  action?: ReactNode;
  footer?: string;
  /** Leaves out the group's background, for content that draws its own. */
  plain?: boolean;
  children?: ReactNode;
}) {
  const palette = usePalette();
  const rows = Children.toArray(children);
  return (
    <View style={styles.section}>
      {title === undefined ? null : <Heading title={title} action={action} />}
      {rows.length === 0 ? null : (
        <View style={plain ? null : [styles.group, { backgroundColor: palette.surface }]}>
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

export type IconName = NonNullable<ImageProps["systemName"]>;

/** An SF Symbol, hidden from screen readers. In a long list, use `Glyph`, which costs less to draw. */
export function Icon({
  name,
  tone,
  color,
  size = 18,
}: {
  name: IconName;
  tone?: Tone;
  /** Overrides the tone. */
  color?: ColorValue;
  size?: number;
}) {
  const palette = usePalette();
  const width = size + 8;
  return (
    <View accessibilityElementsHidden pointerEvents="none">
      <Host style={{ width, height: width }} alignment="center">
        <Image
          systemName={name}
          size={size}
          color={color ?? (tone === undefined ? palette.accent : palette.tone[tone])}
        />
      </Host>
    </View>
  );
}

/**
 * A status as a small mark whose shape differs as well as its colour: a disc
 * is fine, a triangle is a warning, a square failed, a thick ring is working
 * and a thin ring is off.
 */
export function Glyph({ tone, color, size = 10 }: { tone: Tone; color?: string; size?: number }) {
  const palette = usePalette();
  const fill = color ?? palette.tone[tone];
  const box = { width: size, height: size };
  switch (tone) {
    case "ok":
      return <View style={[box, { borderRadius: size / 2, backgroundColor: fill }]} />;
    case "bad":
      return <View style={[box, { borderRadius: size / 5, backgroundColor: fill }]} />;
    case "warn":
      return (
        <View
          style={{
            width: 0,
            height: 0,
            borderLeftWidth: size * 0.6,
            borderRightWidth: size * 0.6,
            borderBottomWidth: size,
            borderLeftColor: "transparent",
            borderRightColor: "transparent",
            borderBottomColor: fill,
          }}
        />
      );
    case "pending":
      return (
        <View
          style={[box, { borderRadius: size / 2, borderWidth: size / 3.2, borderColor: fill }]}
        />
      );
    case "muted":
      return (
        <View style={[box, { borderRadius: size / 2, borderWidth: 1.5, borderColor: fill }]} />
      );
  }
}

/** What a row shows, and what tapping it does. */
export interface RowProps {
  /** The row's main text. */
  title: string;
  icon?: IconName;
  /** A line under the title. */
  detail?: string;
  /** Sets the detail in the fixed-width font, for commits, images and IDs. */
  code?: boolean;
  /** A short value at the row's end, such as a count or a status. */
  value?: string;
  /** Shows the value as a status in this tone, with its mark. */
  tone?: Tone;
  /** Opens what the row names; the row shows a chevron when set. */
  onPress?: () => void;
  /** What tapping does, for screen readers, such as "Opens the overview". */
  hint?: string;
  /** Shows a spinner at the row's end, for work in progress. */
  busy?: boolean;
  /** Sets the title heavier, for the row that names its group. */
  strong?: boolean;
  /** Marks one of several choices, with a tick in place of the chevron when chosen. */
  selected?: boolean;
  /** Turns the chevron into a disclosure arrow, for a row that opens in place. */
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
  code = false,
  value,
  tone,
  onPress,
  hint,
  busy,
  strong = false,
  selected,
}: RowProps) {
  const palette = usePalette();
  const { width, fontScale } = useWindowDimensions();
  const stacked = fontScale >= STACKED_FONT_SCALE || width / fontScale < 350;
  const label = [title, detail, value].filter((part) => part !== undefined).join(", ");
  const content = (
    <>
      {icon === undefined ? null : <Icon name={icon} size={19} />}
      <View style={styles.rowBody}>
        <View style={[styles.rowLine, stacked && styles.rowLineStacked]}>
          <Text style={[styles.title, strong && styles.strong, { color: palette.ink }]}>
            {title}
          </Text>
          {value === undefined ? null : (
            <View style={[styles.valueLine, stacked && styles.valueStacked]}>
              {tone === undefined || tone === "muted" ? null : <Glyph tone={tone} size={9} />}
              <Text style={[styles.value, { color: palette.tone[tone ?? "muted"] }]}>{value}</Text>
            </View>
          )}
        </View>
        {detail === undefined || detail === "" ? null : (
          <Text
            selectable={code && onPress === undefined}
            style={[styles.detail, code && styles.code, { color: palette.muted }]}
          >
            {detail}
          </Text>
        )}
      </View>
      {busy === true ? <ActivityIndicator /> : null}
      {selected === undefined ? (
        onPress === undefined ? null : (
          <Chevron turned={expanded} />
        )
      ) : (
        <View style={styles.tick}>{selected ? <Icon name="checkmark" size={15} /> : null}</View>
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
      accessibilityState={{
        ...(expanded === undefined ? {} : { expanded }),
        ...(selected === undefined ? {} : { selected }),
      }}
      {...(hint === undefined ? {} : { accessibilityHint: hint })}
      onPress={onPress}
      style={({ pressed }) => [styles.row, pressed ? { backgroundColor: palette.pressed } : null]}
    >
      {content}
    </Pressable>
  );
}

/**
 * A row that acts, its title in the accent colour, or the `bad` tone when
 * `destructive`. A `primary` one fills its group: give it a section of its
 * own. A disabled button is dimmed and ignores taps.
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
  const tint = destructive ? palette.tone.bad : palette.accent;
  return (
    <Pressable
      accessibilityRole="button"
      accessibilityState={{ disabled }}
      {...(hint === undefined ? {} : { accessibilityHint: hint })}
      disabled={disabled}
      onPress={onPress}
      style={({ pressed }) => [
        styles.row,
        primary && [styles.primary, { backgroundColor: tint }],
        pressed && (primary ? styles.dimmed : { backgroundColor: palette.pressed }),
        disabled && styles.disabled,
      ]}
    >
      <Text
        style={[
          styles.title,
          primary && styles.primaryText,
          { color: primary ? palette.onAccent : tint },
        ]}
      >
        {title}
      </Text>
    </Pressable>
  );
}

/** A row that turns something on or off. */
export function Toggle({
  title,
  detail,
  value,
  onChange,
  disabled = false,
}: {
  title: string;
  detail?: string;
  value: boolean;
  onChange: (value: boolean) => void;
  disabled?: boolean;
}) {
  const palette = usePalette();
  return (
    <View style={styles.row}>
      <View style={styles.rowBody}>
        <Text style={[styles.title, { color: palette.ink }]}>{title}</Text>
        {detail === undefined ? null : (
          <Text style={[styles.detail, { color: palette.muted }]}>{detail}</Text>
        )}
      </View>
      <Switch
        accessibilityLabel={title}
        {...(detail === undefined ? {} : { accessibilityHint: detail })}
        trackColor={{ true: palette.accent }}
        style={styles.toggle}
        value={value}
        onValueChange={onChange}
        disabled={disabled}
      />
    </View>
  );
}

/** What couldn’t be read and why, with a button that reads it again. */
export function Failed({
  title,
  message,
  reading = false,
  retry,
}: {
  title: string;
  message: string;
  /** Whether it is being read again now. */
  reading?: boolean;
  retry: () => void;
}) {
  return (
    <Section>
      <Row title={title} detail={message} icon="exclamationmark.triangle" />
      <Button title={reading ? "Trying again…" : "Try again"} disabled={reading} onPress={retry} />
    </Section>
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
          <View style={[styles.placeholder, { width, backgroundColor: palette.pressed }]} />
        </View>
      ))}
    </View>
  );
}

/** What a list shows when it has nothing, and what to do about it. */
export function Empty({
  title,
  detail,
  icon,
  children,
}: {
  title: string;
  detail?: string;
  icon: IconName;
  children?: ReactNode;
}) {
  const palette = usePalette();
  return (
    <View style={styles.empty}>
      <Icon name={icon} size={34} tone="muted" />
      <Text style={[styles.emptyTitle, { color: palette.ink }]}>{title}</Text>
      {detail === undefined ? null : (
        <Text style={[styles.emptyDetail, { color: palette.muted }]}>{detail}</Text>
      )}
      {children}
    </View>
  );
}

/** One of a few things to do, drawn large, in a row of `Tiles`. */
interface Tile {
  title: string;
  icon: IconName;
  hint?: string;
  /** What a tap does. The tile is dimmed without one. */
  onPress?: (() => void) | undefined;
}

/** What someone most often does on a screen, as large targets. */
export function Tiles({ tiles }: { tiles: readonly Tile[] }) {
  const palette = usePalette();
  const stacked = useWindowDimensions().fontScale >= STACKED_FONT_SCALE;
  return (
    <View style={styles.tiles}>
      {tiles.map(({ title, icon, hint, onPress }) => (
        <Pressable
          key={title}
          accessibilityRole="button"
          accessibilityLabel={title}
          accessibilityState={{ disabled: onPress === undefined }}
          {...(hint === undefined ? {} : { accessibilityHint: hint })}
          disabled={onPress === undefined}
          onPress={onPress}
          style={({ pressed }) => [
            styles.tile,
            stacked && styles.tileStacked,
            { backgroundColor: palette.surface },
            (pressed || onPress === undefined) && styles.disabled,
          ]}
        >
          <Icon name={icon} size={21} />
          <Text numberOfLines={1} style={[styles.tileText, { color: palette.ink }]}>
            {title}
          </Text>
        </Pressable>
      ))}
    </View>
  );
}

/** A row to type text in, named `label` for screen readers. */
export function Field({ label, style, ...input }: { label: string } & TextInputProps) {
  const palette = usePalette();
  return (
    <TextInput
      accessibilityLabel={label}
      placeholderTextColor={palette.muted}
      selectionColor={palette.accent}
      style={[styles.row, styles.title, styles.field, { color: palette.ink }, style]}
      {...input}
    />
  );
}

/** A text field of a form, under its label. */
export function Input({ label, ...props }: { label: string } & TextInputProps) {
  const palette = usePalette();
  return (
    <View style={styles.inputGroup}>
      <Text style={[styles.label, { color: palette.muted }]}>{label}</Text>
      <Field
        label={label}
        placeholder={label}
        autoCorrect={false}
        autoCapitalize="none"
        {...props}
        style={[styles.inputField, props.style]}
      />
    </View>
  );
}

const symbols: Record<Tone, IconName> = {
  ok: "checkmark.circle.fill",
  bad: "xmark.circle.fill",
  warn: "exclamationmark.triangle.fill",
  pending: "clock.fill",
  muted: "info.circle",
};

/** The most the system text size can multiply a headline's size by. */
const HEADLINE_MAX_SCALE = 1.5;

/** What a screen is about, in `tone`, such as how a deployment went, and a line about it. */
export function Headline({ title, detail, tone }: { title: string; detail?: string; tone: Tone }) {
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
        {detail === undefined || detail === "" ? null : (
          <Text style={[styles.detail, { color: palette.muted }]}>{detail}</Text>
        )}
      </View>
    </View>
  );
}

/** The chevron of a row that opens another screen, or points down and up for one that opens in place. */
function Chevron({ turned }: { turned: boolean | undefined }) {
  const palette = usePalette();
  const angle = turned === undefined ? "45deg" : turned ? "-45deg" : "135deg";
  return (
    <View
      accessibilityElementsHidden
      style={[
        styles.chevron,
        { borderColor: palette.muted, transform: [{ rotate: angle }] },
        turned === undefined ? null : styles.disclosure,
      ]}
    />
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
  return (
    <Pressable
      accessible
      accessibilityLabel={[subject, title, detail, new Date(time).toLocaleString()]
        .filter(Boolean)
        .join(", ")}
      {...(onPress === undefined
        ? {}
        : { accessibilityRole: "button", onPress, accessibilityHint: hint })}
      style={({ pressed }) => [
        styles.entry,
        pressed && onPress !== undefined && { backgroundColor: palette.pressed },
      ]}
    >
      <View style={styles.entryMark}>
        <Glyph tone={tone} />
      </View>
      <View style={styles.rowBody}>
        <View style={styles.rowLine}>
          <Text style={[styles.subject, { color: palette.ink }]}>{subject}</Text>
          <Text style={[styles.time, { color: palette.muted }]}>{ago(time)}</Text>
        </View>
        <Text style={[styles.outcome, { color: palette.tone[tone] }]}>{title}</Text>
        {detail === undefined ? null : (
          <Text numberOfLines={3} style={[styles.detail, { color: palette.muted }]}>
            {detail}
          </Text>
        )}
      </View>
    </Pressable>
  );
}

/** What a route shows when it no longer names the selected profile. */
export function MissingProfile() {
  return (
    <Screen>
      <Section footer="Choose a profile to open on this device.">
        <Row
          title="Back to profiles"
          hint="Shows the installations you can open"
          onPress={() => {
            router.dismissTo("/profiles");
          }}
        />
      </Section>
    </Screen>
  );
}

export function size(bytes: number) {
  if (bytes < 1024) return plural(bytes, "byte");
  const power = Math.min(Math.floor(Math.log2(bytes) / 10), 4);
  return `${(bytes / 1024 ** power).toFixed(1)} ${["KiB", "MiB", "GiB", "TiB"][power - 1] ?? ""}`;
}

/** A count and what it counts, such as `1 replica` or `1,200 requests`. */
export function plural(count: number, noun: string) {
  return `${count.toLocaleString()} ${noun}${count === 1 ? "" : "s"}`;
}

const styles = StyleSheet.create({
  screen: { paddingTop: 8, paddingBottom: 40, gap: 26 },
  section: { gap: 9 },
  heading: {
    flexDirection: "row",
    alignItems: "baseline",
    justifyContent: "space-between",
    gap: 12,
    paddingHorizontal: 16,
  },
  headingText: { fontSize: 17, fontWeight: "600", flexShrink: 1 },
  textButton: { fontSize: 15, fontWeight: "500" },
  group: { borderRadius: 24, borderCurve: "continuous", overflow: "hidden" },
  separator: { height: StyleSheet.hairlineWidth },
  footer: { fontSize: 13, lineHeight: 18, paddingHorizontal: 16 },
  row: {
    flexDirection: "row",
    alignItems: "center",
    minHeight: 50,
    paddingVertical: 13,
    paddingHorizontal: 16,
    gap: 12,
  },
  rowBody: { flex: 1, gap: 3 },
  toggle: { alignSelf: "center" },
  rowLine: { flexDirection: "row", alignItems: "baseline", gap: 12 },
  rowLineStacked: { flexDirection: "column", alignItems: "flex-start", gap: 3 },
  title: { flexShrink: 1, fontSize: 17 },
  strong: { fontWeight: "600" },
  detail: { fontSize: 14, lineHeight: 19 },
  code: { fontFamily: mono, fontSize: 13 },
  valueLine: { flexDirection: "row", alignItems: "center", gap: 7, marginLeft: "auto" },
  value: { fontSize: 16, fontVariant: ["tabular-nums"], textAlign: "right", flexShrink: 1 },
  valueStacked: { marginLeft: 0 },
  primary: { justifyContent: "center" },
  primaryText: { fontWeight: "600" },
  disabled: { opacity: 0.45 },
  dimmed: { opacity: 0.6 },
  placeholder: { height: 12, borderRadius: 6 },
  field: { flexShrink: 0 },
  inputGroup: { paddingHorizontal: 16, paddingTop: 10 },
  label: { fontSize: 13, fontWeight: "500" },
  inputField: { paddingHorizontal: 0, minHeight: 40, paddingTop: 4, paddingBottom: 10 },
  tiles: { flexDirection: "row", flexWrap: "wrap", gap: 10 },
  tile: {
    flexGrow: 1,
    flexBasis: 74,
    alignItems: "center",
    gap: 6,
    paddingTop: 14,
    paddingBottom: 12,
    borderRadius: 20,
    borderCurve: "continuous",
  },
  tileStacked: { flexBasis: "40%" },
  tileText: { fontSize: 13, fontWeight: "500" },
  empty: { alignItems: "center", gap: 8, paddingVertical: 56, paddingHorizontal: 28 },
  emptyTitle: { fontSize: 20, fontWeight: "700", textAlign: "center", marginTop: 6 },
  emptyDetail: { fontSize: 15, lineHeight: 21, textAlign: "center" },
  headline: { flexDirection: "row", gap: 10, paddingHorizontal: 8 },
  headlineText: { flex: 1, gap: 4, paddingVertical: 2 },
  headlineTitle: { fontSize: 22, fontWeight: "700", letterSpacing: -0.4 },
  chevron: {
    width: 8,
    height: 8,
    opacity: 0.55,
    borderTopWidth: 2,
    borderRightWidth: 2,
    marginRight: 2,
  },
  disclosure: { marginHorizontal: 2 },
  tick: { width: 23 },
  entry: { flexDirection: "row", gap: 12, paddingVertical: 13, paddingHorizontal: 16 },
  entryMark: { width: 12, alignItems: "center", paddingTop: 6 },
  subject: { fontSize: 17, fontWeight: "500", flexShrink: 1 },
  outcome: { fontSize: 15, fontWeight: "500" },
  time: { marginLeft: "auto", fontVariant: ["tabular-nums"], fontSize: 14 },
});

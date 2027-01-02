import { Stack } from "expo-router";
import { useHeaderHeight } from "expo-router/react-navigation";
import { memo, useRef, useState, type ReactNode } from "react";
import {
  FlatList,
  KeyboardAvoidingView,
  Pressable,
  StyleSheet,
  Text,
  View,
  useWindowDimensions,
} from "react-native";
import { useSafeAreaInsets } from "react-native-safe-area-context";

import { parseLine } from "./logLine.ts";
import { brand, mono, usePalette } from "./theme.ts";
import { Glyph, Icon, STACKED_FONT_SCALE } from "./ui.tsx";

/** A line of output. */
export interface Printed {
  key: string;
  text: string;
  /** When it was written, shown in a column of its own. Empty to repeat the line above’s. */
  time?: string;
  /** Marks output from stderr. */
  stderr: boolean;
  /** The day that starts with this line. */
  day?: string | undefined;
  /** What wrote the lines from here on. */
  from?: string | undefined;
  /** Which copy of it. */
  copy?: string | undefined;
}

/** The output stops at the header, whose own blur would cover an upside-down list. */
const clear = {
  scrollEdgeEffects: { top: "hidden", bottom: "hidden", left: "hidden", right: "hidden" },
} as const;

/**
 * A screen of output in the fixed-width font, oldest line first. It starts at
 * the newest line and stays there as more arrive, until someone scrolls back.
 */
export function Transcript({
  lines,
  header,
  empty,
  notice,
  onOldest,
}: {
  lines: readonly Printed[];
  header?: ReactNode;
  /** Shown in place of the lines when there are none. */
  empty: ReactNode;
  /** Shown over the newest lines, such as a lost connection. */
  notice?: ReactNode;
  /** Called as the oldest line comes near, to read what is before it. */
  onOldest?: () => void;
}) {
  const palette = usePalette();
  const top = useHeaderHeight();
  const { bottom } = useSafeAreaInsets();
  const list = useRef<FlatList<Printed>>(null);
  const [away, setAway] = useState(false);
  return (
    <KeyboardAvoidingView
      behavior="padding"
      keyboardVerticalOffset={-bottom}
      style={[styles.transcript, { paddingTop: top, backgroundColor: palette.surface }]}
    >
      <Stack.Screen options={clear} />
      {header}
      {lines.length === 0 ? (
        empty
      ) : (
        <FlatList
          ref={list}
          inverted
          data={lines.toReversed()}
          keyExtractor={({ key }) => key}
          renderItem={({ item: { key, ...line } }) => <Line key={key} {...line} />}
          initialNumToRender={40}
          keyboardDismissMode="interactive"
          keyboardShouldPersistTaps="handled"
          contentInsetAdjustmentBehavior="never"
          scrollIndicatorInsets={{ top: bottom }}
          contentContainerStyle={[styles.lines, { paddingTop: bottom + 12 }]}
          maintainVisibleContentPosition={{ minIndexForVisible: 0, autoscrollToTopThreshold: 60 }}
          scrollEventThrottle={100}
          onScroll={({ nativeEvent }) => {
            setAway(nativeEvent.contentOffset.y > 240);
          }}
          {...(onOldest === undefined ? {} : { onEndReached: onOldest, onEndReachedThreshold: 1 })}
        />
      )}
      <View pointerEvents="box-none" style={[styles.overlay, { bottom: bottom + 10 }]}>
        <View style={styles.notice}>{notice}</View>
        {away ? (
          <Pressable
            accessibilityRole="button"
            accessibilityLabel="Jump to the newest line"
            hitSlop={8}
            style={styles.jump}
            onPress={() => {
              list.current?.scrollToOffset({ offset: 0, animated: true });
            }}
          >
            <Icon name="arrow.down" size={17} color={brand.ink} />
          </Pressable>
        ) : null}
      </View>
    </KeyboardAvoidingView>
  );
}

/** Memoized, since a line never changes once written. */
const Line = memo(function Line({ text, time, stderr, day, from, copy }: Omit<Printed, "key">) {
  const palette = usePalette();
  const stacked = useWindowDimensions().fontScale >= STACKED_FONT_SCALE;
  const line = parseLine(text, { stderr, dated: time !== undefined });
  const marked = line.tone === "bad" || line.tone === "warn" ? line.tone : undefined;
  return (
    <View>
      {day === undefined ? null : <Text style={[styles.day, { color: palette.muted }]}>{day}</Text>}
      {from === undefined ? null : (
        <View style={styles.from}>
          <Text style={[styles.name, { color: palette.ink }]}>{from}</Text>
          <Text style={[styles.copy, { color: palette.muted }]}>{copy}</Text>
          <View style={[styles.rule, { backgroundColor: palette.line }]} />
        </View>
      )}
      <View
        style={[
          styles.line,
          stacked && styles.stacked,
          marked !== undefined && { backgroundColor: `${palette.tone[marked]}1f` },
        ]}
      >
        {marked === undefined ? null : (
          <View style={styles.mark}>
            <Glyph tone={marked} size={7} />
          </View>
        )}
        {time === undefined || (stacked && time === "") ? null : (
          <Text style={[styles.time, !stacked && styles.column, { color: palette.muted }]}>
            {time}
          </Text>
        )}
        <Text
          selectable
          accessibilityLabel={[
            marked === "bad" ? "Error" : marked === "warn" ? "Warning" : null,
            time,
            line.text,
            line.fields,
          ]
            .filter(Boolean)
            .join(", ")}
          style={[
            styles.text,
            !stacked && styles.fill,
            { color: line.tone === "muted" ? palette.muted : palette.ink },
          ]}
        >
          {line.text}
          {line.fields === undefined ? null : (
            <Text style={{ color: palette.muted }}>{`  ${line.fields}`}</Text>
          )}
        </Text>
      </View>
    </View>
  );
});

const styles = StyleSheet.create({
  lines: { flexGrow: 1, justifyContent: "flex-end", paddingBottom: 8 },
  transcript: { flex: 1 },
  day: { fontSize: 13, fontWeight: "600", textAlign: "center", paddingTop: 18 },
  from: {
    flexDirection: "row",
    alignItems: "baseline",
    gap: 8,
    paddingTop: 18,
    paddingBottom: 6,
    paddingLeft: 18,
  },
  name: { fontSize: 14, fontWeight: "600" },
  copy: { fontFamily: mono, fontSize: 11.5 },
  rule: { flex: 1, height: StyleSheet.hairlineWidth, alignSelf: "center" },
  line: { flexDirection: "row", gap: 10, paddingLeft: 18, paddingRight: 14, paddingVertical: 3 },
  stacked: { flexDirection: "column", gap: 1, paddingVertical: 6 },
  mark: { position: "absolute", left: 6, top: 8 },
  time: { fontFamily: mono, fontSize: 11, lineHeight: 17, fontVariant: ["tabular-nums"] },
  column: { width: 58 },
  text: { fontFamily: mono, fontSize: 12.5, lineHeight: 17 },
  fill: { flex: 1 },
  overlay: {
    position: "absolute",
    left: 16,
    right: 16,
    flexDirection: "row",
    alignItems: "flex-end",
    gap: 10,
  },
  notice: { flex: 1, alignItems: "flex-start" },
  jump: {
    width: 44,
    height: 44,
    borderRadius: 22,
    alignItems: "center",
    justifyContent: "center",
    backgroundColor: brand.ground,
  },
});

import { Stack } from "expo-router";
import { useHeaderHeight } from "expo-router/react-navigation";
import { memo, useRef, useState, type ReactNode } from "react";
import { FlatList, KeyboardAvoidingView, Pressable, StyleSheet, Text, View } from "react-native";
import { useSafeAreaInsets } from "react-native-safe-area-context";

import { brand, mono, usePalette } from "./theme.ts";
import { Icon } from "./ui.tsx";

/** A line of output. */
export interface Printed {
  key: string;
  text: string;
  /** When it was written, shown before the text. */
  time?: string;
  /** Marks output from stderr. */
  failed: boolean;
  /** Names what wrote the lines from here on, and which copy of it. */
  from?: { name: string; id: string };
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
  empty,
  notice,
  onOldest,
}: {
  lines: readonly Printed[];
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
      {lines.length === 0 ? (
        empty
      ) : (
        <FlatList
          ref={list}
          inverted
          data={lines.toReversed()}
          keyExtractor={({ key }) => key}
          renderItem={({ item }) => <Line line={item} />}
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
const Line = memo(function Line({ line: { text, time, failed, from } }: { line: Printed }) {
  const palette = usePalette();
  return (
    <View>
      {from === undefined ? null : (
        <Text style={[styles.from, { color: palette.accent }]}>
          {from.name} <Text style={{ color: palette.muted }}>{from.id}</Text>
        </Text>
      )}
      <Text
        selectable
        accessibilityLabel={[failed ? "Error output" : null, time, text].filter(Boolean).join(", ")}
        style={[
          styles.text,
          { color: palette.ink, borderLeftColor: failed ? palette.tone.bad : "transparent" },
        ]}
      >
        {time === undefined ? null : <Text style={{ color: palette.muted }}>{time} </Text>}
        {text}
      </Text>
    </View>
  );
});

const styles = StyleSheet.create({
  lines: { flexGrow: 1, justifyContent: "flex-end", paddingBottom: 8 },
  transcript: { flex: 1 },
  from: {
    fontSize: 13,
    fontWeight: "600",
    paddingTop: 12,
    paddingBottom: 3,
    paddingHorizontal: 16,
  },
  text: {
    fontFamily: mono,
    fontSize: 12.5,
    lineHeight: 18,
    paddingLeft: 13,
    paddingRight: 14,
    paddingVertical: 1.5,
    borderLeftWidth: 3,
  },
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

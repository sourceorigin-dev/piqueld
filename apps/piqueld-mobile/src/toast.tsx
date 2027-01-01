import { useEffect, useState, useSyncExternalStore } from "react";
import { AccessibilityInfo, Animated, Pressable, StyleSheet, Text } from "react-native";
import { useSafeAreaInsets } from "react-native-safe-area-context";

import { brand, type Tone } from "./theme.ts";
import { Glyph } from "./ui.tsx";

interface Toast {
  text: string;
  tone: Tone;
}

/** How long a confirmation stays, in milliseconds. */
const SHOWN = 3200;

let current: Toast | undefined;
const listeners = new Set<() => void>();

function show(next: Toast | undefined) {
  current = next;
  for (const listener of listeners) listener();
}

function subscribe(listener: () => void) {
  listeners.add(listener);
  return () => {
    listeners.delete(listener);
  };
}

/** Confirm a finished action above the tab bar, without interrupting. Also read by VoiceOver. */
export function toast(text: string, tone: Tone = "ok") {
  show({ text, tone });
  AccessibilityInfo.announceForAccessibility(text);
}

/** Where confirmations appear. Render it once, over the navigator. */
export function ToastHost() {
  const shown = useSyncExternalStore(subscribe, () => current);
  const insets = useSafeAreaInsets();
  const [progress] = useState(() => new Animated.Value(0));
  useEffect(() => {
    if (shown === undefined) return;
    const move = (toValue: number, duration: number) =>
      Animated.timing(progress, { toValue, duration, useNativeDriver: true });
    progress.setValue(0);
    const animation = Animated.sequence([move(1, 200), Animated.delay(SHOWN), move(0, 160)]);
    animation.start(({ finished }) => {
      if (finished) show(undefined);
    });
    return () => {
      animation.stop();
    };
  }, [shown, progress]);
  if (shown === undefined) return null;
  return (
    <Animated.View
      pointerEvents="box-none"
      style={[
        styles.host,
        {
          bottom: insets.bottom + 64,
          opacity: progress,
          transform: [
            { translateY: progress.interpolate({ inputRange: [0, 1], outputRange: [12, 0] }) },
          ],
        },
      ]}
    >
      <Pressable
        accessible={false}
        style={styles.toast}
        onPress={() => {
          show(undefined);
        }}
      >
        <Glyph tone={shown.tone} color={brand.tone[shown.tone]} />
        <Text style={styles.text}>{shown.text}</Text>
      </Pressable>
    </Animated.View>
  );
}

const styles = StyleSheet.create({
  host: { position: "absolute", left: 20, right: 20, alignItems: "center" },
  toast: {
    flexDirection: "row",
    alignItems: "center",
    gap: 10,
    paddingHorizontal: 18,
    paddingVertical: 13,
    borderRadius: 22,
    borderCurve: "continuous",
    backgroundColor: brand.ground,
    boxShadow: "0 6px 24px rgba(20, 12, 35, 0.28)",
  },
  text: { color: brand.ink, fontSize: 15, fontWeight: "500", flexShrink: 1 },
});

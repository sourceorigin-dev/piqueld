import { Host, Picker } from "@expo/ui";
import { Pressable, StyleSheet, Text, View } from "react-native";

import { usePalette } from "./theme.ts";
import { Field, Icon } from "./ui.tsx";

export function Search({
  label,
  value,
  onChange,
}: {
  label: string;
  value: string;
  onChange: (value: string) => void;
}) {
  const palette = usePalette();
  return (
    <View style={[styles.search, { backgroundColor: palette.surface }]}>
      <Icon name="magnifyingglass" tone="muted" size={16} />
      <View style={styles.input}>
        <Field
          label={label}
          placeholder={label}
          value={value}
          onChangeText={onChange}
          autoCapitalize="none"
          autoCorrect={false}
          returnKeyType="search"
          clearButtonMode="always"
        />
      </View>
    </View>
  );
}

interface Options<T extends string> {
  choices: readonly T[];
  value: T;
  onChange: (choice: T) => void;
}

export function Menu<T extends string>({
  choices,
  value,
  onChange,
  label,
}: Options<T> & { label: string }) {
  const palette = usePalette();
  return (
    <Host matchContents seedColor={palette.accent}>
      <Picker<T> selectedValue={value} onValueChange={onChange} accessibilityLabel={label}>
        {choices.map((choice) => (
          <Picker.Item key={choice} label={choice} value={choice} />
        ))}
      </Picker>
    </Host>
  );
}

export function Filters<T extends string>({ choices, value, onChange }: Options<T>) {
  const palette = usePalette();
  return (
    <View style={styles.choices}>
      {choices.map((choice) => {
        const selected = choice === value;
        return (
          <Pressable
            key={choice}
            accessibilityRole="button"
            accessibilityState={{ selected }}
            onPress={() => {
              onChange(choice);
            }}
            style={({ pressed }) => [styles.touch, pressed && styles.pressed]}
          >
            <Text
              style={[
                styles.choice,
                choices.length >= 4
                  ? { paddingHorizontal: choices.length === 5 ? 6 : 9, fontSize: 13 }
                  : null,
                {
                  color: selected ? palette.page : palette.muted,
                  backgroundColor: selected ? palette.ink : palette.surface,
                },
              ]}
            >
              {choice}
            </Text>
          </Pressable>
        );
      })}
    </View>
  );
}

const styles = StyleSheet.create({
  search: { flexDirection: "row", alignItems: "center", paddingLeft: 10, borderRadius: 14 },
  input: { flex: 1, marginLeft: -12 },
  choices: { flexDirection: "row", flexWrap: "wrap", columnGap: 7, rowGap: 4 },
  touch: { minHeight: 44, justifyContent: "center", maxWidth: "100%" },
  choice: {
    paddingHorizontal: 13,
    paddingVertical: 8,
    fontSize: 14,
    fontWeight: "600",
    borderRadius: 18,
    overflow: "hidden",
  },
  pressed: { opacity: 0.6 },
});

export const periods = ["24 hours", "7 days", "30 days"] as const;
export const daysIn = { "24 hours": 1, "7 days": 7, "30 days": 30, "365 days": 365 } as const;

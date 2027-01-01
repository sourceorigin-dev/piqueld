import { Host, HStack, Image, Menu as NativeMenu, Picker, Spacer, Text } from "@expo/ui/swift-ui";
import {
  accessibilityLabel,
  accessibilityValue,
  contentShape,
  foregroundStyle,
  frame,
  padding,
  pickerStyle,
  shapes,
  tag,
} from "@expo/ui/swift-ui/modifiers";
import { Keyboard, StyleSheet, View } from "react-native";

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

export function Menu<T extends string>({
  choices,
  value,
  onChange,
  label,
  compact = false,
}: {
  choices: readonly T[];
  value: T;
  onChange: (choice: T) => void;
  label: string;
  compact?: boolean;
}) {
  const palette = usePalette();
  const picker = (
    <Picker<T>
      selection={value}
      onSelectionChange={(choice) => {
        Keyboard.dismiss();
        onChange(choice);
      }}
      modifiers={[pickerStyle(compact ? "menu" : "inline"), accessibilityLabel(label)]}
    >
      {choices.map((choice) => (
        <Text key={choice} modifiers={[tag(choice)]}>
          {choice}
        </Text>
      ))}
    </Picker>
  );
  if (compact)
    return (
      <Host matchContents seedColor={palette.accent}>
        {picker}
      </Host>
    );
  return (
    <View style={[styles.menu, { backgroundColor: palette.surface }]}>
      <Host matchContents={{ vertical: true }} seedColor={palette.accent}>
        <NativeMenu
          modifiers={[accessibilityLabel(label), accessibilityValue(value)]}
          label={
            <HStack
              spacing={6}
              modifiers={[
                padding({ horizontal: 16, vertical: 10 }),
                frame({ minHeight: 48 }),
                contentShape(shapes.rectangle()),
              ]}
            >
              <Text modifiers={[foregroundStyle(palette.ink)]}>{label}</Text>
              <Spacer />
              <Text modifiers={[foregroundStyle(palette.accent)]}>{value}</Text>
              <Image systemName="chevron.up.chevron.down" size={12} color={palette.muted} />
            </HStack>
          }
        >
          {picker}
        </NativeMenu>
      </Host>
    </View>
  );
}

const styles = StyleSheet.create({
  menu: { borderRadius: 24, borderCurve: "continuous", overflow: "hidden" },
  search: { flexDirection: "row", alignItems: "center", paddingLeft: 10, borderRadius: 14 },
  input: { flex: 1, marginLeft: -12 },
});

export const periods = ["24 hours", "7 days", "30 days"] as const;
export const daysIn = { "24 hours": 1, "7 days": 7, "30 days": 30, "365 days": 365 } as const;

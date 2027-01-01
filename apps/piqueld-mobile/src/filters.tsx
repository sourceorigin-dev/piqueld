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

/** A row of a form that chooses one of a few values from a native menu. */
export function Menu<T extends string>({
  choices,
  value,
  onChange,
  label,
}: {
  choices: readonly T[];
  value: T;
  onChange: (choice: T) => void;
  label: string;
}) {
  const palette = usePalette();
  const picker = (
    <Picker<T>
      selection={value}
      onSelectionChange={(choice) => {
        Keyboard.dismiss();
        onChange(choice);
      }}
      modifiers={[pickerStyle("inline"), accessibilityLabel(label)]}
    >
      {choices.map((choice) => (
        <Text key={choice} modifiers={[tag(choice)]}>
          {choice}
        </Text>
      ))}
    </Picker>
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
});

export const periods = ["24 hours", "7 days", "30 days"] as const;
export const daysIn = { "24 hours": 1, "7 days": 7, "30 days": 30, "365 days": 365 } as const;

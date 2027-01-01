import { Alert } from "react-native";

/** Ask for a name to replace `before`, and hand on one that differs. */
export function askName(before: string, accepted: (name: string) => void) {
  Alert.prompt(
    "New name",
    undefined,
    [
      { text: "Cancel", style: "cancel" },
      {
        text: "Continue",
        onPress: (value) => {
          const name = value?.trim() ?? "";
          if (name !== "" && name !== before) accepted(name);
        },
      },
    ],
    "plain-text",
    before,
  );
}

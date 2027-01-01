import * as WebBrowser from "expo-web-browser";
import { useState } from "react";
import { Alert } from "react-native";

import { refresh, type ViewProfile } from "./profileScreen.tsx";
import { Row, Section } from "./ui.tsx";

export function DashboardLinks({
  profile,
  links,
}: {
  profile: Pick<ViewProfile, "origin" | "id">;
  links: Record<string, string>;
}) {
  const [opening, setOpening] = useState<string>();
  const origin = profile.origin;
  if (origin === undefined) return null;
  async function open(path: string) {
    if (opening !== undefined || origin === undefined) return;
    setOpening(path);
    try {
      await WebBrowser.openBrowserAsync(origin + path, { dismissButtonStyle: "done" });
      await refresh(profile.id);
    } catch (error) {
      Alert.alert("Couldn’t open the dashboard", error instanceof Error ? error.message : origin);
    } finally {
      setOpening(undefined);
    }
  }
  return (
    <Section
      title="Dashboard"
      footer={`${origin}\nCheck the browser account before making changes. It may differ from this profile.`}
    >
      {Object.entries(links).map(([title, path]) => (
        <Row
          key={path}
          title={title}
          icon="safari"
          busy={opening === path}
          hint="Opens the dashboard in a browser sheet"
          onPress={() => {
            void open(path);
          }}
        />
      ))}
    </Section>
  );
}

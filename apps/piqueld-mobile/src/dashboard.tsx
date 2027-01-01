import * as WebBrowser from "expo-web-browser";
import { useState } from "react";
import { Alert } from "react-native";

import { refresh, type ViewProfile } from "./profileScreen.tsx";
import { Row, Section } from "./ui.tsx";

type DashboardProfile = Pick<ViewProfile, "origin" | "id">;

export function DashboardLinks({
  profile,
  links,
}: {
  profile: DashboardProfile;
  links: Record<string, string>;
}) {
  const origin = profile.origin;
  if (origin === undefined) return null;
  return (
    <Section
      title="Dashboard"
      footer={`${origin}\nCheck the browser account before making changes. It may differ from this profile.`}
    >
      {Object.entries(links).map(([title, path]) => (
        <DashboardLink key={path} profile={profile} title={title} path={path} />
      ))}
    </Section>
  );
}

export function DashboardLink({
  profile,
  title,
  path,
  detail,
}: {
  profile: DashboardProfile;
  title: string;
  path: string;
  detail?: string;
}) {
  const [opening, setOpening] = useState(false);
  const origin = profile.origin;
  if (origin === undefined) return null;
  async function open() {
    if (opening || origin === undefined) return;
    setOpening(true);
    try {
      await WebBrowser.openBrowserAsync(origin + path, { dismissButtonStyle: "done" });
      await refresh(profile.id);
    } catch (error) {
      Alert.alert("Couldn’t open the dashboard", error instanceof Error ? error.message : origin);
    } finally {
      setOpening(false);
    }
  }
  return (
    <Row
      title={title}
      {...(detail === undefined ? {} : { detail })}
      icon="safari"
      busy={opening}
      hint="Opens the dashboard in a browser sheet"
      onPress={() => {
        void open();
      }}
    />
  );
}

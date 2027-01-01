import { Stack } from "expo-router";

import { usePalette } from "@/theme.ts";

/** Each tab starts at its own screen, and opens the shared ones above it. */
export const unstable_settings = {
  home: { anchor: "index" },
  apps: { anchor: "applications" },
  activity: { anchor: "activity" },
  server: { anchor: "admin" },
};

const titles = {
  accounts: "People and agents",
  audit: "Audit trail",
  move: "Move dashboard",
  updates: "Updates",
  manage: "Application settings",
  connections: "Connections",
  volumes: "Volumes",
  secrets: "Secrets",
  settings: "Daemon settings",
  daemon: "Health",
  promotion: "Promotion",
  editor: "Manifest",
  "applications/[application]": "Application",
  "applications/[application]/[environment]": "Environment",
  "applications/[application]/[environment]/[deployment]": "Deployment",
};

/** One tab’s stack of screens. */
export default function TabLayout() {
  const palette = usePalette();
  const root = (title: string) => ({ title, headerLargeTitleEnabled: true });
  return (
    <Stack
      screenOptions={{
        headerTransparent: true,
        headerBackButtonDisplayMode: "minimal",
        headerShadowVisible: false,
        contentStyle: { backgroundColor: palette.page },
      }}
    >
      <Stack.Screen name="index" options={root("Home")} />
      <Stack.Screen name="applications" options={root("Apps")} />
      <Stack.Screen name="activity" options={root("Activity")} />
      <Stack.Screen name="admin" options={root("Server")} />
      {Object.entries(titles).map(([name, title]) => (
        <Stack.Screen key={name} name={name} options={{ title }} />
      ))}
    </Stack>
  );
}

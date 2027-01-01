import { router, Stack } from "expo-router";

import { usePalette } from "@/theme.ts";

/** Each tab starts at its own screen, and opens the shared ones above it. */
export const unstable_settings = {
  home: { anchor: "index" },
  apps: { anchor: "applications" },
  activity: { anchor: "activity" },
  server: { anchor: "admin" },
};

const titles = {
  "accounts/index": "People and agents",
  "accounts/[person]": "Account",
  "accounts/credential": "Credential",
  analytics: "Deployment analytics",
  audit: "Audit trail",
  build: "Output",
  builds: "Builds and jobs",
  diagnostic: "Diagnostic",
  events: "Events",
  move: "Move dashboard",
  updates: "Updates",
  manage: "Application settings",
  "connections/[connection]": "Connection",
  volumes: "Volumes",
  secrets: "Secrets",
  settings: "Daemon settings",
  daemon: "Health",
  promotion: "Promotion",
  editor: "Edit manifest",
  "applications/[application]": "Application",
  "applications/[application]/previews": "Previews",
  "applications/[application]/releases": "Releases",
  "applications/[application]/release": "Release",
  "applications/[application]/manifest": "Manifest",
  "applications/[application]/[environment]": "Environment",
  "applications/[application]/[environment]/deployments": "Deployments",
  "applications/[application]/[environment]/details": "Release, volumes and links",
  "applications/[application]/[environment]/logs": "Logs",
  "applications/[application]/[environment]/terminal": "Terminal",
  "applications/[application]/[environment]/traffic": "Traffic",
  "applications/[application]/[environment]/[deployment]": "Deployment",
  "applications/[application]/[environment]/[deployment]/configuration": "Configuration",
};

/** Forms, which cover the tab until they are sent or dismissed. */
const sheets = {
  "accounts/create": "Give access",
  "accounts/grants": "Change access",
  "applications/[application]/new-preview": "New preview",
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
      {Object.entries(sheets).map(([name, title]) => (
        <Stack.Screen
          key={name}
          name={name}
          options={{
            title,
            presentation: "modal",
            unstable_headerLeftItems: () => [
              {
                type: "button",
                label: "Close",
                accessibilityLabel: "Close",
                icon: { type: "sfSymbol", name: "xmark" },
                onPress: router.back,
              },
            ],
          }}
        />
      ))}
    </Stack>
  );
}

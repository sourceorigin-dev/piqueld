/**
 * The app's root: a native stack of its screens, whose header, colours and
 * status bar follow the system appearance.
 */

import { DarkTheme, DefaultTheme, Stack, ThemeProvider } from "expo-router";
import { StatusBar } from "expo-status-bar";
import { useEffect } from "react";
import { AppState, useColorScheme } from "react-native";

import { profiles } from "../profileScreen.tsx";
import { usePalette } from "../theme.ts";

export default function RootLayout() {
  useEffect(() => {
    const subscription = AppState.addEventListener("change", (state) => {
      if (state === "active") void profiles.queries.invalidateQueries();
    });
    return () => {
      subscription.remove();
    };
  }, []);
  const dark = useColorScheme() === "dark";
  const palette = usePalette();
  const base = dark ? DarkTheme : DefaultTheme;
  return (
    <ThemeProvider value={{ ...base, colors: { ...base.colors, primary: palette.accent } }}>
      <StatusBar style="auto" />
      <Stack
        screenOptions={{
          headerBackButtonDisplayMode: "minimal",
          headerShadowVisible: false,
          contentStyle: { backgroundColor: palette.page },
        }}
      >
        <Stack.Screen name="index" options={{ title: "Profiles", headerShown: false }} />
        <Stack.Screen name="add-profile" options={{ title: "Add profile" }} />
        <Stack.Screen name="profiles/[profile]/index" options={{ title: "Overview" }} />
        <Stack.Screen name="profiles/[profile]/accounts" options={{ title: "Accounts" }} />
        <Stack.Screen name="profiles/[profile]/audit" options={{ title: "Audit trail" }} />
        <Stack.Screen name="profiles/[profile]/move" options={{ title: "Move dashboard" }} />
        <Stack.Screen name="profiles/[profile]/admin" options={{ title: "Administration" }} />
        <Stack.Screen name="profiles/[profile]/updates" options={{ title: "Updates" }} />
        <Stack.Screen
          name="profiles/[profile]/manage"
          options={{ title: "Application settings" }}
        />
        <Stack.Screen name="profiles/[profile]/connections" options={{ title: "Connections" }} />
        <Stack.Screen name="profiles/[profile]/volumes" options={{ title: "Volumes" }} />
        <Stack.Screen name="profiles/[profile]/secrets" options={{ title: "Secrets" }} />
        <Stack.Screen name="profiles/[profile]/settings" options={{ title: "Settings" }} />
        <Stack.Screen name="profiles/[profile]/daemon" options={{ title: "Daemon" }} />
        <Stack.Screen name="profiles/[profile]/promotion" options={{ title: "Promotion" }} />
        <Stack.Screen name="profiles/[profile]/activity" options={{ title: "Activity" }} />
        <Stack.Screen name="profiles/[profile]/applications" options={{ title: "Applications" }} />
        <Stack.Screen
          name="profiles/[profile]/applications/[application]"
          options={{ title: "Environments" }}
        />
        <Stack.Screen
          name="profiles/[profile]/applications/[application]/[environment]"
          options={{ title: "Environment", headerLargeTitleEnabled: false }}
        />
        <Stack.Screen
          name="profiles/[profile]/applications/[application]/[environment]/[deployment]"
          options={{ title: "Deployment", headerLargeTitleEnabled: false }}
        />
      </Stack>
    </ThemeProvider>
  );
}

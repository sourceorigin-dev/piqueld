/**
 * The app's root: a native stack of its screens, whose header, colours and
 * status bar follow the system appearance.
 */

import { DarkTheme, DefaultTheme, Stack, ThemeProvider } from "expo-router";
import { StatusBar } from "expo-status-bar";
import { useEffect } from "react";
import { AppState, Image, useColorScheme } from "react-native";

import darkWordmark from "../../assets/wordmark-dark.png";
import lightWordmark from "../../assets/wordmark-light.png";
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
        <Stack.Screen
          name="index"
          options={{
            title: "Profiles",
            headerTitle: () => (
              <Image
                source={dark ? darkWordmark : lightWordmark}
                style={{ width: 99, height: 28 }}
                accessibilityLabel="piqueld"
              />
            ),
          }}
        />
        <Stack.Screen name="add-profile" options={{ title: "Add profile" }} />
        <Stack.Screen name="profiles/[profile]/index" options={{ title: "Overview" }} />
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

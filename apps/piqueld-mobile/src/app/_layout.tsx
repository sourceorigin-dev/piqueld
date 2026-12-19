/**
 * The app's root: a native stack whose header, colours and status bar follow
 * the system appearance, inside the safe area provider the screens inset
 * themselves with.
 */

import { DarkTheme, DefaultTheme, Stack, ThemeProvider } from "expo-router";
import { StatusBar } from "expo-status-bar";
import { useColorScheme } from "react-native";
import { SafeAreaProvider } from "react-native-safe-area-context";

import { usePalette } from "../theme.ts";

export default function RootLayout() {
  const dark = useColorScheme() === "dark";
  const palette = usePalette();
  const base = dark ? DarkTheme : DefaultTheme;
  return (
    <SafeAreaProvider>
      <ThemeProvider value={{ ...base, colors: { ...base.colors, primary: palette.accent } }}>
        <StatusBar style="auto" />
        <Stack
          screenOptions={{
            headerLargeTitleEnabled: true,
            headerLargeTitleShadowVisible: false,
          }}
        >
          <Stack.Screen name="index" options={{ title: "Profiles" }} />
          <Stack.Screen name="profiles/[profile]/index" options={{ title: "Overview" }} />
          <Stack.Screen
            name="profiles/[profile]/applications"
            options={{ title: "Applications" }}
          />
          <Stack.Screen name="auth/return" options={{ headerShown: false, animation: "none" }} />
        </Stack>
      </ThemeProvider>
    </SafeAreaProvider>
  );
}

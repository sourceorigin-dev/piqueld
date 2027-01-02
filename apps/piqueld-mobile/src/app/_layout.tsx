/**
 * The app's root: a native stack of its screens, whose header, colours and
 * status bar follow the system appearance.
 */

import { DarkTheme, DefaultTheme, Stack, ThemeProvider } from "expo-router";
import { StatusBar } from "expo-status-bar";
import { useEffect, useState } from "react";
import { useColorScheme } from "react-native";

import { useUnlocked } from "@/appLock.ts";
import { sheet } from "@/header.tsx";
import { usePalette } from "@/theme.ts";
import { ToastHost } from "@/toast.tsx";

/** Keeps the profiles under a link that opens another screen. */
export const unstable_settings = { anchor: "profiles/index" };

export default function RootLayout() {
  const dark = useColorScheme() === "dark";
  const palette = usePalette();
  const unlocked = useUnlocked();
  const [ready, setReady] = useState(false);
  useEffect(() => {
    if (unlocked) setReady(true);
  }, [unlocked]);
  if (!ready) return null;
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
        <Stack.Screen name="index" options={{ headerShown: false, animation: "none" }} />
        <Stack.Screen name="profiles/index" options={{ title: "Profiles", headerShown: false }} />
        <Stack.Screen name="profiles/[profile]" options={{ headerShown: false }} />
        <Stack.Screen name="add-profile" options={{ ...sheet, title: "Add profile" }} />
      </Stack>
      <ToastHost />
    </ThemeProvider>
  );
}

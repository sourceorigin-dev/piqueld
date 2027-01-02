/**
 * The app's root: a native stack of its screens, whose header, colours and
 * status bar follow the system appearance.
 */

import { clearLastNotificationResponse, useLastNotificationResponse } from "expo-notifications";
import { DarkTheme, DefaultTheme, router, Stack, ThemeProvider } from "expo-router";
import { StatusBar } from "expo-status-bar";
import { useEffect, useState } from "react";
import { useColorScheme } from "react-native";

import { alertKey } from "@/alerts.ts";
import { useUnlocked } from "@/appLock.ts";
import { ProfileDrafts, useLeaveProfile } from "@/drafts.tsx";
import { sheet } from "@/header.tsx";
import { changeProfile, profiles } from "@/profileScreen.tsx";
import { usePalette } from "@/theme.ts";
import { ToastHost } from "@/toast.tsx";

/** Keeps the profiles under a link that opens another screen. */
export const unstable_settings = { anchor: "profiles/index" };

/** Open the profile a tapped alert is about, or the list when this phone no longer has it. */
function useTappedAlert(unlocked: boolean): void {
  const tapped = useLastNotificationResponse();
  const leave = useLeaveProfile();
  const [consumed] = useState(() => new Set<string>());
  const [accepted, accept] = useState<typeof tapped>();
  useEffect(() => {
    if (!unlocked || tapped === undefined || tapped === null) return;
    const { identifier } = tapped.notification.request;
    clearLastNotificationResponse();
    if (consumed.has(identifier)) return;
    consumed.add(identifier);
    leave(() => {
      accept(tapped);
    });
  }, [consumed, leave, tapped, unlocked]);

  useEffect(() => {
    if (!unlocked || accepted === undefined || accepted === null) return;
    accept(undefined);
    const key = alertKey(accepted.notification.request.content.data);
    changeProfile(() => {
      const profile = key === undefined ? undefined : profiles.alerted(key);
      router.dismissTo("/profiles");
      if (profile === undefined) return;
      profiles.select(profile);
      router.push({ pathname: "/profiles/[profile]", params: { profile: profile.id } });
    });
  }, [accepted, unlocked]);
}

export default function RootLayout() {
  return (
    <ProfileDrafts>
      <Navigation />
    </ProfileDrafts>
  );
}

function Navigation() {
  const dark = useColorScheme() === "dark";
  const palette = usePalette();
  const unlocked = useUnlocked();
  const [ready, setReady] = useState(false);
  useTappedAlert(ready && unlocked);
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

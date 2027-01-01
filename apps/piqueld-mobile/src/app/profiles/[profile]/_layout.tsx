import { useLocalSearchParams } from "expo-router";
import { NativeTabs } from "expo-router/native-tabs";

import { ProfileProvider } from "@/profileScreen.tsx";
import { usePalette } from "@/theme.ts";

/** One installation: its tabs, over the profile they all read. */
export default function ProfileLayout() {
  const { profile: id } = useLocalSearchParams<{ profile: string }>();
  const palette = usePalette();
  return (
    <ProfileProvider id={id} key={id}>
      <NativeTabs tintColor={palette.accent} minimizeBehavior="onScrollDown">
        <NativeTabs.Trigger name="(home)">
          <NativeTabs.Trigger.Icon sf={{ default: "house", selected: "house.fill" }} />
          <NativeTabs.Trigger.Label>Home</NativeTabs.Trigger.Label>
        </NativeTabs.Trigger>
        <NativeTabs.Trigger name="(apps)">
          <NativeTabs.Trigger.Icon
            sf={{ default: "square.grid.2x2", selected: "square.grid.2x2.fill" }}
          />
          <NativeTabs.Trigger.Label>Apps</NativeTabs.Trigger.Label>
        </NativeTabs.Trigger>
        <NativeTabs.Trigger name="(activity)">
          <NativeTabs.Trigger.Icon sf="waveform.path.ecg" />
          <NativeTabs.Trigger.Label>Activity</NativeTabs.Trigger.Label>
        </NativeTabs.Trigger>
        <NativeTabs.Trigger name="(server)">
          <NativeTabs.Trigger.Icon sf="server.rack" />
          <NativeTabs.Trigger.Label>Server</NativeTabs.Trigger.Label>
        </NativeTabs.Trigger>
      </NativeTabs>
    </ProfileProvider>
  );
}

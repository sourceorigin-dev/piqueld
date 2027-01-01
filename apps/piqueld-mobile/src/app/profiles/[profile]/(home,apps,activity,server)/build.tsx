import { useLocalSearchParams } from "expo-router";

import { BuildOutput } from "@/builds.tsx";
import { ProfileFrame } from "@/profileScreen.tsx";

export default function Screen() {
  const { id, title, running } = useLocalSearchParams<{
    id: string;
    title?: string;
    running?: string;
  }>();
  return (
    <ProfileFrame bare>
      {(profile) => (
        <BuildOutput
          profile={profile}
          id={Number(id)}
          title={title ?? "Output"}
          running={running !== undefined}
        />
      )}
    </ProfileFrame>
  );
}

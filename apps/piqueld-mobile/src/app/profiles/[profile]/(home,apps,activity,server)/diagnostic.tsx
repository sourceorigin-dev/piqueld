import { useLocalSearchParams } from "expo-router";

import { Diagnostic } from "@/diagnostic.tsx";
import { ProfileFrame } from "@/profileScreen.tsx";

export default function Screen() {
  const { id } = useLocalSearchParams<{ id: string }>();
  return <ProfileFrame>{(profile) => <Diagnostic profile={profile} id={id} />}</ProfileFrame>;
}

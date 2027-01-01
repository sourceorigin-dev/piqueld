import { useLocalSearchParams } from "expo-router";

import { Unavailable, useSelection } from "@/browse.tsx";
import { ProfileScreen, type ViewProfile } from "@/profileScreen.tsx";
import { ReleaseDetail } from "@/releases.tsx";

export default function Screen() {
  return <ProfileScreen content={Content} />;
}

function Content({ profile }: { profile: ViewProfile }) {
  const { release } = useLocalSearchParams<{ release: string }>();
  const { application } = useSelection(profile);
  return application === undefined ? (
    <Unavailable />
  ) : (
    <ReleaseDetail profile={profile} application={application} id={release} />
  );
}

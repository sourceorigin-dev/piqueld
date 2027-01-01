import { Unavailable, useSelection } from "@/browse.tsx";
import { ProfileScreen, type ViewProfile } from "@/profileScreen.tsx";
import { Releases } from "@/releases.tsx";

export default function Screen() {
  return <ProfileScreen bare content={Content} />;
}

function Content({ profile }: { profile: ViewProfile }) {
  const { application } = useSelection(profile);
  return application === undefined ? (
    <Unavailable />
  ) : (
    <Releases profile={profile} application={application} />
  );
}

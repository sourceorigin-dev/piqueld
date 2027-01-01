import { Unavailable, useSelection } from "@/browse.tsx";
import { Manifest } from "@/manifest.tsx";
import { ProfileScreen, type ViewProfile } from "@/profileScreen.tsx";

export default function Screen() {
  return <ProfileScreen content={Content} />;
}

function Content({ profile }: { profile: ViewProfile }) {
  const { application } = useSelection(profile);
  return application === undefined ? (
    <Unavailable />
  ) : (
    <Manifest profile={profile} application={application} />
  );
}

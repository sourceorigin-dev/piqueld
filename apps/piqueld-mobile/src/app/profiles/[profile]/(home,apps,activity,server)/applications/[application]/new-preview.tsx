import { Unavailable, useSelection } from "@/browse.tsx";
import { NewPreview } from "@/previews.tsx";
import { ProfileScreen, type ViewProfile } from "@/profileScreen.tsx";

export default function Screen() {
  return <ProfileScreen content={Content} />;
}

function Content({ profile }: { profile: ViewProfile }) {
  const { application } = useSelection(profile);
  return application === undefined ? (
    <Unavailable />
  ) : (
    <NewPreview profile={profile} application={application} />
  );
}

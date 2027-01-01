import { Events } from "@/events.tsx";
import { ProfileScreen, type ViewProfile } from "@/profileScreen.tsx";

export default function Activity() {
  return <ProfileScreen bare content={Content} />;
}

function Content({ profile }: { profile: ViewProfile }) {
  return <Events profile={profile} />;
}

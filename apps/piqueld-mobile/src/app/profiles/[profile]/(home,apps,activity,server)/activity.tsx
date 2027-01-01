import { router } from "expo-router";

import { Events } from "@/events.tsx";
import { ProfileScreen, type ViewProfile } from "@/profileScreen.tsx";

export default function Activity() {
  return <ProfileScreen bare content={Content} />;
}

function Content({ profile }: { profile: ViewProfile }) {
  return (
    <Events
      profile={profile}
      actions={[
        {
          title: "Builds and jobs",
          icon: "hammer",
          run: () => {
            router.push({
              pathname: "/profiles/[profile]/builds",
              params: { profile: profile.id },
            });
          },
        },
        {
          title: "Deployment analytics",
          icon: "chart.bar",
          run: () => {
            router.push({
              pathname: "/profiles/[profile]/analytics",
              params: { profile: profile.id },
            });
          },
        },
      ]}
    />
  );
}

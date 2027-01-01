import { router } from "expo-router";
import { permitted } from "../../../commands.ts";
import { ProfileScreen, type ViewProfile } from "../../../profileScreen.tsx";
import { Row, Section } from "../../../ui.tsx";

export default function Administration() {
  return <ProfileScreen content={Content} />;
}
function Content({ profile }: { profile: ViewProfile }) {
  const params = { profile: profile.id };
  const system = profile.origin === undefined || permitted(profile, undefined, "system:read");
  if (!system && !permitted(profile, undefined, "settings:manage"))
    return <Row title="No installation access" detail="You need system:read or settings:manage." />;
  return (
    <>
      <Section title="Installation">
        {system || permitted(profile, undefined, "settings:manage") ? (
          <Row
            title="Settings"
            icon="slider.horizontal.3"
            detail="Resources, limits and retention"
            onPress={() => {
              router.push({ pathname: "/profiles/[profile]/settings", params });
            }}
          />
        ) : null}
        {system ? (
          <Row
            title="Daemon"
            icon="server.rack"
            detail="Resources and diagnostic checks"
            onPress={() => {
              router.push({ pathname: "/profiles/[profile]/daemon", params });
            }}
          />
        ) : null}
      </Section>
    </>
  );
}

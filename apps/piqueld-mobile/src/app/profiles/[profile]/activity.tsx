import { useLocalSearchParams } from "expo-router";

import { Unavailable, useSelection } from "../../../browse.tsx";
import { Events } from "../../../events.tsx";
import { ProfileScreen, type ViewProfile } from "../../../profileScreen.tsx";
import { Row, Section } from "../../../ui.tsx";

export default function Activity() {
  return <ProfileScreen content={Content} />;
}

function Content({ profile }: { profile: ViewProfile }) {
  const params = useLocalSearchParams<{ environment?: string }>();
  const { application, environment } = useSelection(profile);
  if (params.environment !== undefined && environment === undefined) return <Unavailable />;
  return (
    <>
      {environment === undefined || application === undefined ? null : (
        <Section>
          <Row title={application.name} value={environment.name} />
        </Section>
      )}
      <Events profile={profile} environment={environment} />
    </>
  );
}

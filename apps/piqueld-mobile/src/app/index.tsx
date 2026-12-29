/** The first screen: the installations the app can show. */

import { router } from "expo-router";

import { profiles } from "../profiles.ts";
import { Row, Screen, Section } from "../ui.tsx";

export default function Profiles() {
  return (
    <Screen>
      <Section
        title="Installations"
        footer="The sample installation shows made-up data, so you can try the app without a piqueld daemon. Signing in to your own daemon comes in a later version."
      >
        {profiles.map((profile) => (
          <Row
            key={profile.id}
            title={profile.name}
            detail={profile.sample ? "Sample data" : profile.origin}
            hint="Opens its overview"
            onPress={() => {
              router.push({ pathname: "/profiles/[profile]", params: { profile: profile.id } });
            }}
          />
        ))}
      </Section>
    </Screen>
  );
}

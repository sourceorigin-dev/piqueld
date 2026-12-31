/** The first screen: the installations the app can show, and adding one. */

import { router } from "expo-router";

import { useProfiles } from "../profiles.ts";
import { Button, Row, Screen, Section } from "../ui.tsx";

export default function Profiles() {
  const profiles = useProfiles();
  return (
    <Screen>
      <Section
        title="Installations"
        footer="The sample installation shows made-up data, so you can try the app without a piqueld daemon. The app keeps a daemon you sign in to until it closes."
      >
        {profiles.map((profile) => (
          <Row
            key={profile.id}
            title={profile.name}
            detail={
              profile.session === undefined ? "Sample data" : profile.session.account.username
            }
            hint="Opens its overview"
            onPress={() => {
              router.push({ pathname: "/profiles/[profile]", params: { profile: profile.id } });
            }}
          />
        ))}
      </Section>
      <Section>
        <Button
          title="Add profile"
          hint="Signs in to your daemon's dashboard"
          onPress={() => {
            router.push("/add-profile");
          }}
        />
      </Section>
    </Screen>
  );
}

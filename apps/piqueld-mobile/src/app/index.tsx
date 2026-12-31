import { router } from "expo-router";

import { changeProfile, profiles, useProfiles } from "../profileScreen.tsx";
import { sample } from "../sample.ts";
import { Button, Row, Screen, Section } from "../ui.tsx";

declare const process: { env: { EXPO_PUBLIC_PIQUELD_REVISION?: string } };
const revision = process.env.EXPO_PUBLIC_PIQUELD_REVISION;

function open(profile: string): void {
  router.push({ pathname: "/profiles/[profile]", params: { profile } });
}

export default function Profiles() {
  const list = useProfiles();
  return (
    <Screen>
      {list === undefined ? (
        <Section footer="Couldn’t read saved profiles. Unlock this iPhone and try again.">
          <Button title="Try again" onPress={profiles.restore} />
        </Section>
      ) : (
        <Section title="Installations">
          {list.map((profile, index) => (
            <Row
              key={profile.id}
              title={profile.name}
              detail={
                profile.name === new URL(profile.origin).host
                  ? profile.account.username
                  : `${profile.account.username}\n${profile.origin}`
              }
              {...(!profile.signedIn
                ? { value: "Signed out" }
                : index === 0
                  ? { value: "Selected", tone: "ok" as const }
                  : {})}
              hint="Opens this profile"
              onPress={() => {
                changeProfile(() => {
                  profiles.select(profile);
                  open(profile.id);
                });
              }}
            />
          ))}
          <Button
            title="Add profile"
            hint="Signs in to your daemon’s dashboard"
            onPress={() => {
              router.push("/add-profile");
            }}
          />
        </Section>
      )}
      <Section {...(revision === undefined ? {} : { footer: `Build ${revision}` })}>
        <Row
          title={sample.name}
          detail="Explore with made-up data"
          onPress={() => {
            open(sample.id);
          }}
        />
      </Section>
    </Screen>
  );
}

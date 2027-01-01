import { router } from "expo-router";

import { Image, StyleSheet, useColorScheme } from "react-native";

import darkWordmark from "../../../assets/wordmark-dark.png";
import lightWordmark from "../../../assets/wordmark-light.png";
import { changeProfile, profiles, useProfiles } from "@/profileScreen.tsx";
import { sample } from "@/sample.ts";
import { Button, Row, Screen, Section, Failed } from "@/ui.tsx";

declare const process: { env: { EXPO_PUBLIC_PIQUELD_REVISION?: string } };
const revision = process.env.EXPO_PUBLIC_PIQUELD_REVISION;

function open(profile: string): void {
  router.push({ pathname: "/profiles/[profile]", params: { profile } });
}

export default function Profiles() {
  const dark = useColorScheme() === "dark";
  const list = useProfiles();
  return (
    <Screen>
      <Image
        source={dark ? darkWordmark : lightWordmark}
        style={styles.wordmark}
        accessibilityLabel="piqueld"
      />
      {list === undefined ? (
        <Failed
          title="Couldn’t read saved profiles"
          message="Unlock this iPhone and try again."
          retry={profiles.restore}
        />
      ) : (
        <>
          {list.length === 0 ? null : (
            <Section title="Profiles">
              {list.map((profile, index) => (
                <Row
                  key={profile.id}
                  icon="server.rack"
                  title={profile.name}
                  detail={
                    profile.name === new URL(profile.origin).host
                      ? profile.account.username
                      : `${profile.account.username}\n${profile.origin}`
                  }
                  {...(!profile.signedIn
                    ? { value: "Signed out" }
                    : index === 0
                      ? { value: "Open", tone: "ok" as const }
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
            </Section>
          )}
          <Section>
            <Button
              title="Add profile"
              hint="Signs in to your server’s dashboard"
              onPress={() => {
                router.push("/add-profile");
              }}
            />
          </Section>
        </>
      )}
      <Section {...(revision === undefined ? {} : { footer: `Build ${revision}` })}>
        <Row
          title={sample.name}
          icon="cube.transparent"
          detail={"Look around with example data, without signing in"}
          onPress={() => {
            open(sample.id);
          }}
        />
      </Section>
    </Screen>
  );
}

const styles = StyleSheet.create({
  wordmark: { width: 99, height: 28, alignSelf: "center" },
});

import { router } from "expo-router";

import { Image, StyleSheet, Text, useColorScheme, View } from "react-native";

import darkWordmark from "../../../assets/wordmark-dark.png";
import lightWordmark from "../../../assets/wordmark-light.png";
import mark from "../../../assets/icon.png";
import { usePalette } from "@/theme.ts";
import { changeProfile, profiles, useProfiles } from "@/profileScreen.tsx";
import { LockSettings } from "@/lockSettings.tsx";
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
  const welcome = list?.length === 0;
  return (
    <Screen>
      {welcome ? null : (
        <Image
          source={dark ? darkWordmark : lightWordmark}
          style={styles.wordmark}
          accessibilityLabel="piqueld"
        />
      )}
      {list === undefined ? (
        <Failed
          title="Couldn’t read saved profiles"
          message="Unlock this iPhone and try again."
          retry={profiles.restore}
        />
      ) : (
        <>
          {welcome ? <Welcome /> : null}
          {welcome ? null : (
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
              primary={welcome}
              title={welcome ? "Sign in" : "Add profile"}
              hint="Signs in to your server’s dashboard"
              onPress={() => {
                router.push("/add-profile");
              }}
            />
          </Section>
        </>
      )}
      <Section
        {...(welcome ? { title: "Just looking?" } : {})}
        {...(revision === undefined ? {} : { footer: `Build ${revision}` })}
      >
        <Row
          title={sample.name}
          icon="cube.transparent"
          detail={"Fix a failed deployment offline. No sign-in needed."}
          onPress={() => {
            open(sample.id);
          }}
        />
      </Section>
      <LockSettings />
    </Screen>
  );
}

function Welcome() {
  const palette = usePalette();
  return (
    <View style={styles.welcome}>
      <Image source={mark} style={styles.logo} accessible={false} />
      <Text accessibilityRole="header" style={[styles.heading, { color: palette.ink }]}>
        Welcome to piqueld
      </Text>
      <Text style={[styles.intro, { color: palette.muted }]}>
        Use your dashboard address and passkey to follow deployments, read logs and manage services.
      </Text>
    </View>
  );
}

const styles = StyleSheet.create({
  wordmark: { width: 99, height: 28, alignSelf: "center" },
  welcome: {
    paddingTop: 64,
    alignItems: "center",
    paddingHorizontal: 10,
    gap: 12,
    paddingBottom: 8,
  },
  logo: { width: 88, height: 88, borderRadius: 21, borderCurve: "continuous", marginBottom: 10 },
  heading: { fontSize: 32, fontWeight: "700", textAlign: "center", letterSpacing: -1 },
  intro: { fontSize: 17, lineHeight: 24, textAlign: "center", maxWidth: 360 },
});

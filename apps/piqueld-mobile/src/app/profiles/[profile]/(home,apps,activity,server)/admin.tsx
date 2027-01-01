import { router } from "expo-router";

import { permitted } from "@/commands.ts";
import { ProfileScreen, type ViewProfile } from "@/profileScreen.tsx";
import { checks, useHealth } from "@/readiness.tsx";
import { Row, Section, type RowProps } from "@/ui.tsx";

export default function Server() {
  return <ProfileScreen content={Content} />;
}

/** Each screen about the installation itself, grouped by what it is about. */
function Content({ profile }: { profile: ViewProfile }) {
  const params = { profile: profile.id };
  const system = profile.origin === undefined || permitted(profile, undefined, "system:read");
  const manage = system || permitted(profile, undefined, "settings:manage");
  return (
    <>
      {system ? (
        <Section>
          <Health profile={profile} />
          <Row
            title="Updates"
            icon="arrow.triangle.2.circlepath"
            onPress={() => {
              router.push({ pathname: "/profiles/[profile]/updates", params });
            }}
          />
          <Row
            title="Volumes"
            icon="externaldrive"
            onPress={() => {
              router.push({ pathname: "/profiles/[profile]/volumes", params });
            }}
          />
        </Section>
      ) : null}
      <Section title="Access">
        <Row
          title="People and agents"
          icon="person.2"
          onPress={() => {
            router.push({ pathname: "/profiles/[profile]/accounts", params });
          }}
        />
        <Row
          title="Audit trail"
          icon="list.bullet.rectangle"
          onPress={() => {
            router.push({ pathname: "/profiles/[profile]/audit", params });
          }}
        />
      </Section>
      {manage ? (
        <>
          <Section title="Configuration">
            <Row
              title="Daemon settings"
              icon="slider.horizontal.3"
              onPress={() => {
                router.push({ pathname: "/profiles/[profile]/settings", params });
              }}
            />
          </Section>
        </>
      ) : null}
    </>
  );
}

/** The way to the daemon’s checks, with the worst of them in a word. */
function Health({ profile }: { profile: ViewProfile }) {
  const rows = checks(useHealth(profile));
  const worst = rows.find(({ tone }) => tone === "bad") ?? rows.find(({ tone }) => tone === "warn");
  const summary: Pick<RowProps, "value" | "tone"> =
    rows.length === 0 ? {} : { value: worst?.title ?? "Ready", tone: worst?.tone ?? "ok" };
  return (
    <Row
      title="Health"
      icon="waveform.path.ecg"
      {...summary}
      onPress={() => {
        router.push({ pathname: "/profiles/[profile]/daemon", params: { profile: profile.id } });
      }}
    />
  );
}

import { router } from "expo-router";

import { permitted } from "@/commands.ts";
import { checks, summary } from "@/healthStatus.ts";
import { ProfileScreen, type ViewProfile } from "@/profileScreen.tsx";
import { useHealth } from "@/readiness.tsx";
import { Row, Section, type IconName, type RowProps } from "@/ui.tsx";
import { webhookAccess } from "@/webhooks.ts";

import type { Connection } from "./connections/[connection].tsx";

export default function Server() {
  return <ProfileScreen content={Content} />;
}

/** Each screen about the installation itself, grouped by what it is about. */
function Content({ profile }: { profile: ViewProfile }) {
  const params = { profile: profile.id };
  const system = profile.origin === undefined || permitted(profile, undefined, "system:read");
  const manage = system || permitted(profile, undefined, "settings:manage");
  const link = (title: string, icon: IconName, connection: Connection) => (
    <Row
      title={title}
      icon={icon}
      onPress={() => {
        router.push({
          pathname: "/profiles/[profile]/connections/[connection]",
          params: { ...params, connection },
        });
      }}
    />
  );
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
          {link("Capacity", "gauge.with.dots.needle.33percent", "capacity")}
        </Section>
      ) : null}
      {webhookAccess(profile, profile.origin === undefined).list ? (
        <Section>
          <Row
            title="Webhooks"
            detail="Slack, Discord and JSON destinations for this server"
            icon="paperplane"
            onPress={() => {
              router.push({ pathname: "/profiles/[profile]/webhooks", params });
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
          <Section title="Network">
            {link("Addresses", "globe", "addresses")}
            {link("DNS providers", "point.3.connected.trianglepath.dotted", "dns")}
            {link("Certificates", "lock.shield", "certificates")}
            {link("Cloudflare Tunnel", "cloud", "tunnel")}
            {link("Tailscale", "network", "tailscale")}
          </Section>
          <Section title="Code and builds">
            {link("GitHub App", "chevron.left.forwardslash.chevron.right", "github")}
            {link("SSH repositories", "key", "repositories")}
            {link("Build machine", "hammer", "builder")}
          </Section>
          <Section title="Configuration">
            <Row
              title="Daemon settings"
              icon="slider.horizontal.3"
              onPress={() => {
                router.push({ pathname: "/profiles/[profile]/settings", params });
              }}
            />
            {link("Telemetry", "chart.xyaxis.line", "telemetry")}
            {system ? link("Host configuration", "doc.text", "host") : null}
          </Section>
        </>
      ) : null}
    </>
  );
}

/** The way to the daemon’s checks, with the worst of them in a word. */
function Health({ profile }: { profile: ViewProfile }) {
  const { server } = summary(checks(useHealth(profile)));
  return (
    <Row
      title="Health"
      icon="waveform.path.ecg"
      {...server}
      onPress={() => {
        router.push({ pathname: "/profiles/[profile]/daemon", params: { profile: profile.id } });
      }}
    />
  );
}

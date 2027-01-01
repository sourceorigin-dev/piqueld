import { DashboardLinks } from "../../../dashboard.tsx";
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
  return (
    <>
      <Section title="Access">
        <Row
          title="Accounts"
          detail="People, agents and pending links"
          icon="person.2"
          onPress={() => {
            router.push({ pathname: "/profiles/[profile]/accounts", params });
          }}
        />
        <Row
          title="Audit trail"
          icon="list.bullet.rectangle"
          detail="Requests, outcomes and verification"
          onPress={() => {
            router.push({ pathname: "/profiles/[profile]/audit", params });
          }}
        />
      </Section>
      {system || permitted(profile, undefined, "settings:manage") ? (
        <Section title="Installation">
          <Row
            title="Settings"
            icon="slider.horizontal.3"
            detail="Resources, limits and retention"
            onPress={() => {
              router.push({ pathname: "/profiles/[profile]/settings", params });
            }}
          />
          {system ? (
            <Row
              title="Updates"
              icon="arrow.triangle.2.circlepath"
              detail="Versions, rollback and database backups"
              onPress={() => {
                router.push({ pathname: "/profiles/[profile]/updates", params });
              }}
            />
          ) : null}
          {system ? (
            <Row
              title="Volumes"
              icon="externaldrive"
              detail="Storage and detached data"
              onPress={() => {
                router.push({ pathname: "/profiles/[profile]/volumes", params });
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
      ) : null}
      <DashboardLinks
        profile={profile}
        links={{
          "Invite people": "/dashboard/accounts",
          "Create an agent": "/dashboard/agents/new",
          "Manage agents": "/dashboard/agents",
          ...(system || permitted(profile, undefined, "settings:manage")
            ? {
                "Networking and ingress": "/dashboard/settings?tab=networking",
                Connections: "/dashboard/settings?tab=connections",
              }
            : {}),
          ...(system
            ? { Host: "/dashboard/settings?tab=host", "System status": "/dashboard/system" }
            : {}),
        }}
      />
    </>
  );
}

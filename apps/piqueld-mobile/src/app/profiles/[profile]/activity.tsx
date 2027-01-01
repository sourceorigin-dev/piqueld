import { Diagnostic } from "../../../diagnostic.tsx";
import { DashboardLinks } from "../../../dashboard.tsx";
import { Stack, useLocalSearchParams } from "expo-router";

import { useState } from "react";
import { Analytics } from "../../../analytics.tsx";
import { Builds } from "../../../builds.tsx";
import { Menu } from "../../../filters.tsx";
import { Unavailable, useSelection } from "../../../browse.tsx";
import { Events } from "../../../events.tsx";
import { ProfileScreen, type ViewProfile } from "../../../profileScreen.tsx";
import { Row, Section } from "../../../ui.tsx";

const views = ["Events", "Builds and jobs", "Analytics"] as const;

export default function Activity() {
  return <ProfileScreen content={Content} />;
}

function Content({ profile }: { profile: ViewProfile }) {
  const params = useLocalSearchParams<{
    environment?: string;
    view?: string;
    diagnostic?: string;
    operation?: string;
    attempt?: string;
  }>();
  const [view, setView] = useState<(typeof views)[number]>(
    params.view === "builds" ? "Builds and jobs" : "Events",
  );
  const { application, environment } = useSelection(profile);
  if (params.environment !== undefined && environment === undefined) return <Unavailable />;
  if (typeof params.diagnostic === "string")
    return <Diagnostic profile={profile} id={params.diagnostic} />;
  if (typeof params.operation === "string")
    return (
      <>
        <Stack.Screen options={{ title: "Deployment events" }} />
        <Events
          profile={profile}
          environment={environment}
          operation={params.operation}
          attempt={params.attempt === undefined ? undefined : Number(params.attempt)}
        />
      </>
    );
  return (
    <>
      {environment === undefined || application === undefined ? null : (
        <Section>
          <Row title={application.name} value={environment.name} />
        </Section>
      )}
      <Menu label="Activity" choices={views} value={view} onChange={setView} />
      {view === "Analytics" ? (
        <Analytics profile={profile} environment={environment} />
      ) : view === "Events" ? (
        <Events profile={profile} environment={environment} />
      ) : (
        <Builds profile={profile} environment={environment} />
      )}
      {environment === undefined ? (
        <DashboardLinks
          profile={profile}
          links={{
            "Error diagnostics": "/dashboard/errors",
            "Traffic and analytics": "/dashboard/analytics",
            "Event history": "/dashboard/events",
            "Build history": "/dashboard/builds",
          }}
        />
      ) : null}
    </>
  );
}

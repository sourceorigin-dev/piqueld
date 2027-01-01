import { PreviewActions } from "../../../../previews.tsx";
import { settle, type Schemas } from "@piqueld/client";
import { router, Stack, useLocalSearchParams } from "expo-router";
import { useState } from "react";

import { Releases } from "../../../../releases.tsx";
import { Manifest } from "../../../../manifest.tsx";
import { Menu } from "../../../../filters.tsx";
import { samplePreviews } from "../../../../sample.ts";
import { resourceFailure, responseObject } from "../../../../session.ts";
import {
  Read,
  PageActions,
  deploymentLink,
  Unavailable,
  useSelection,
} from "../../../../browse.tsx";
import { running } from "../../../../deploymentStatus.ts";
import { ProfileScreen, type ViewProfile } from "../../../../profileScreen.tsx";
import { Row, Section } from "../../../../ui.tsx";

const tabs = ["Environments", "Previews", "Releases", "Manifest"] as const;

export default function Application() {
  return <ProfileScreen content={Content} />;
}

function Content({ profile }: { profile: ViewProfile }) {
  const { view } = useLocalSearchParams<{ view?: string }>();
  const [tab, setTab] = useState<(typeof tabs)[number]>(
    view === "manifest" ? "Manifest" : "Environments",
  );
  const { application } = useSelection(profile);
  if (application === undefined) return <Unavailable />;
  return (
    <>
      <Stack.Screen options={{ title: application.name }} />
      <Menu label="View" choices={tabs} value={tab} onChange={setTab} />
      {tab === "Releases" ? (
        <Releases profile={profile} application={application} />
      ) : tab === "Manifest" ? (
        <Manifest profile={profile} application={application} />
      ) : tab === "Previews" ? (
        <Previews profile={profile} application={application.id} />
      ) : (
        <Section>
          {application.environments.length === 0 ? <Row title="No environments yet" /> : null}
          {application.environments.map((environment) => {
            const status = running(environment);
            return (
              <Row
                key={environment.id}
                title={environment.name}
                value={status.label}
                tone={status.tone}
                {...(environment.kind?.type === "preview" ? { detail: "Preview" } : {})}
                {...deploymentLink(profile.id, application.id, environment.id)}
              />
            );
          })}
        </Section>
      )}
      {tab === "Environments" ? (
        <Section>
          <Row
            title="Stored secrets"
            icon="key"
            detail="Values and mount access"
            onPress={() => {
              router.push({
                pathname: "/profiles/[profile]/secrets",
                params: { profile: profile.id, application: application.id },
              });
            }}
          />
          <Row
            title="Application settings"
            icon="gearshape"
            detail="Environments, sources and access"
            onPress={() => {
              router.push({
                pathname: "/profiles/[profile]/manage",
                params: { profile: profile.id, application: application.id },
              });
            }}
          />
        </Section>
      ) : null}
      <PageActions profile={profile} application={application.id} />
    </>
  );
}

function branchState(branch: Schemas["BranchState"]) {
  switch (branch.state) {
    case "moved":
      return `Branch moved from ${branch.deployed.slice(0, 8)} to ${branch.head.slice(0, 8)}`;
    case "exists":
      return `Branch head ${branch.head.slice(0, 8)}`;
    case "gone":
      return "Branch removed";
    case "local":
      return "Local changes";
    case "unknown":
      return "Branch state unknown";
  }
}

function Previews({ profile, application }: { profile: ViewProfile; application: string }) {
  return (
    <Read<Schemas["PreviewView"][]>
      profile={profile}
      label="previews"
      resource={`previews/${application}`}
      sample={() => samplePreviews.filter(({ preview }) => preview.application_id === application)}
      load={async (client, signal) => {
        const result = await settle(
          client.GET("/api/v1/applications/{id}/previews", {
            signal,
            params: { path: { id: application } },
          }),
        );
        if (!result.ok) throw resourceFailure(result.failure);
        const data = responseObject(result.data)?.data;
        if (
          !Array.isArray(data) ||
          data.some(
            (row) =>
              responseObject(row.preview)?.application_id !== application ||
              row.preview.kind?.type !== "preview" ||
              responseObject(row.status)?.environment_id !== row.preview.id ||
              !Array.isArray(row.hostnames) ||
              responseObject(row.branch) === undefined,
          )
        )
          throw new Error("The dashboard returned invalid previews.");
        return data;
      }}
    >
      {(rows) => (
        <>
          <PreviewActions profile={profile} application={application} rows={rows} />
          <Section plain>
            {rows.length === 0 ? <Row title="No previews yet" /> : null}
            {rows.map(({ preview, status, branch, sync, hostnames }) => {
              const state = running({ ...preview, status });
              return (
                <Row
                  key={preview.id}
                  title={
                    preview.kind?.type === "preview"
                      ? [preview.kind.branch, preview.kind.slot].filter(Boolean).join(" • ")
                      : preview.name
                  }
                  value={state.label}
                  tone={state.tone}
                  detail={[
                    [branchState(branch), sync === "following" ? "Auto-sync" : null]
                      .filter(Boolean)
                      .join(" · "),
                    ...hostnames,
                  ].join("\n")}
                  {...deploymentLink(profile.id, application, preview.id)}
                />
              );
            })}
          </Section>
        </>
      )}
    </Read>
  );
}

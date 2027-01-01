import { settle, type Schemas } from "@piqueld/client";

import { deploymentLink, Read, Unavailable, useSelection } from "@/browse.tsx";
import { running } from "@/deploymentStatus.ts";
import { PreviewActions } from "@/previews.tsx";
import { ProfileScreen, type ViewProfile } from "@/profileScreen.tsx";
import { samplePreviews } from "@/sample.ts";
import { resourceFailure, responseObject } from "@/session.ts";
import { Empty, Row, Section } from "@/ui.tsx";

export default function Screen() {
  return <ProfileScreen content={Content} />;
}

function Content({ profile }: { profile: ViewProfile }) {
  const { application } = useSelection(profile);
  return application === undefined ? (
    <Unavailable />
  ) : (
    <Previews profile={profile} application={application.id} />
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
          {rows.length === 0 ? (
            <Empty
              icon="arrow.triangle.branch"
              title="No previews yet"
              detail="A preview runs a branch or local changes next to your other environments."
            />
          ) : null}
          <Section>
            {rows.map(({ preview, status, branch, sync, hostnames }) => {
              const state = running({ ...preview, status });
              return (
                <Row
                  key={preview.id}
                  title={
                    preview.kind?.type === "preview"
                      ? [preview.kind.branch, preview.kind.slot].filter(Boolean).join(" / ")
                      : preview.name
                  }
                  value={state.label}
                  tone={state.tone}
                  detail={[
                    [branchState(branch), sync === "following" ? "deploys on push" : null]
                      .filter(Boolean)
                      .join(", "),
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

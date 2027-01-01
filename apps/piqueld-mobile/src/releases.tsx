import { settle, type Schemas } from "@piqueld/client";
import { useState } from "react";

import { Read, deploymentLink } from "./browse.tsx";
import { reviewPromotion } from "./controls.tsx";
import { validDeploymentId } from "./deployments.ts";
import { usePages } from "./history.tsx";
import type { ViewProfile } from "./profileScreen.tsx";
import { sampleReleases } from "./sample.ts";
import { envelope, resourceFailure, responseObject } from "./session.ts";
import { Row, Section } from "./ui.tsx";

export const availability = {
  present: "Available",
  pullable: "Pull by digest",
  unavailable: "Unavailable",
  unknown: "Unknown",
};

export interface Release {
  id: string;
  time: number;
  commit?: string | null;
  state: keyof typeof availability;
  images: { name: string; image: string; source: string }[];
  destinations: Schemas["ReleasePromotion"][];
}
type Application = Schemas["ApplicationSummary"];

function summarize(row: Schemas["ReleaseView"], application: string): Release {
  if (
    responseObject(row)?.application_id !== application ||
    typeof row.id !== "string" ||
    responseObject(row.release)?.sources === undefined
  )
    throw new Error("The dashboard returned an unexpected release.");
  return {
    id: row.id,
    time: row.created_at_ms,
    commit: row.release.commit ?? null,
    state: row.availability?.state ?? "unknown",
    images: Object.entries(row.release.sources).map(([name, value]) =>
      value.type === "image"
        ? { name, image: value.digest_reference, source: value.requested }
        : { name, image: value.image_id, source: `Built from ${value.commit}` },
    ),
    destinations: row.promotions ?? [],
  };
}

export function Releases({
  profile,
  application,
}: {
  profile: ViewProfile;
  application: Application;
}) {
  const pages = usePages<string>("releases", profile);
  const [selected, select] = useState<string>();
  const cursor = pages.cursor;
  const targets = application.environments.filter(
    (env) => env.source.type === "promoted" && !env.delete_intent && env.kind?.type !== "preview",
  );
  return (
    <Read<{ items: Release[]; next?: string | null }>
      profile={profile}
      sensitive
      resource={`releases/${application.id}/${cursor ?? ""}`}
      label="releases"
      sample={() => ({ items: sampleReleases(application) })}
      load={async (client, signal) => {
        const result = await settle(
          client.GET("/api/v1/applications/{id}/releases", {
            params: {
              path: { id: application.id },
              ...(cursor === undefined ? {} : { query: { cursor } }),
            },
            signal,
          }),
        );
        if (!result.ok) throw resourceFailure(result.failure);
        const data = envelope(result.data);
        if (!Array.isArray(data?.items))
          throw new Error("The dashboard returned an invalid release list.");
        return {
          items: data.items.map((row) => summarize(row, application.id)),
          next: data.next_cursor ?? null,
        };
      }}
    >
      {({ items, next }) => (
        <>
          {pages.newer}
          {items.length === 0 ? <Row title="No releases yet" /> : null}
          {items.map(({ id, time, commit, state, images, destinations }) => {
            const open = selected === id;
            return (
              <Section key={id}>
                <Row
                  icon="shippingbox"
                  expanded={open}
                  title={typeof commit === "string" ? `Commit ${commit.slice(0, 8)}` : id}
                  value={availability[state]}
                  tone={state === "present" ? "ok" : state === "unavailable" ? "bad" : "warn"}
                  detail={new Date(time).toLocaleString()}
                  hint={open ? "Hides release details" : "Shows service images and deployments"}
                  onPress={() => {
                    select(open ? undefined : id);
                  }}
                />
                {open ? (
                  <Row title="Release" detail={[id, commit].filter(Boolean).join("\n")} />
                ) : null}
                {open
                  ? images.map(({ name, image, source }) => (
                      <Row key={name} title={name} detail={`${source}\n${image}`} />
                    ))
                  : null}
                {open
                  ? destinations.map(({ environment_id, deployment_id, origin, created_at_ms }) => {
                      const env = application.environments.find(
                        (item) => item.id === environment_id,
                      );
                      const action =
                        origin.type === "restore"
                          ? "Restored"
                          : origin.type === "promotion"
                            ? "Promoted"
                            : "Deployed";
                      return (
                        <Row
                          key={deployment_id}
                          title={`${action} to ${env?.name ?? environment_id}`}
                          detail={new Date(created_at_ms).toLocaleString()}
                          {...(env !== undefined && validDeploymentId(deployment_id)
                            ? deploymentLink(profile.id, application.id, env.id, deployment_id)
                            : {})}
                        />
                      );
                    })
                  : null}
                {open
                  ? targets.map((env) => (
                      <Row
                        key={env.id}
                        title={`Review for ${env.name}`}
                        icon="arrow.up.circle"
                        hint="Checks this release against the destination without deploying it"
                        onPress={() => {
                          reviewPromotion(profile.id, env, id);
                        }}
                      />
                    ))
                  : null}
              </Section>
            );
          })}
          {pages.older(next)}
        </>
      )}
    </Read>
  );
}

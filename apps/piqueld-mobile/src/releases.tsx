import { settle, type Schemas } from "@piqueld/client";
import { router } from "expo-router";

import { deploymentLink, Unavailable } from "./browse.tsx";
import { reviewPromotion } from "./controls.tsx";
import { validDeploymentId } from "./deployments.ts";
import { List, usePages, type Pages } from "./list.tsx";
import type { ViewProfile } from "./profileScreen.tsx";
import { sampleReleases } from "./sample.ts";
import { envelope, resourceFailure, responseObject } from "./session.ts";
import { clock, dateTime, day } from "./time.ts";
import { Empty, Loading, Row, Section } from "./ui.tsx";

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

function useReleases(profile: ViewProfile, application: Application): Pages<Release> {
  return usePages<Release>({
    profile,
    resource: `releases/${application.id}`,
    sample: (simulation) => sampleReleases(application, simulation.deployments),
    load: async (client, signal, cursor) => {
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
        next: data.next_cursor,
      };
    },
  });
}

function name({ commit, id }: Release) {
  return typeof commit === "string" ? commit.slice(0, 8) : id;
}

function state({ state }: Release) {
  return {
    value: availability[state],
    tone: ({ present: "ok", pullable: "muted", unavailable: "bad", unknown: "warn" } as const)[
      state
    ],
  };
}

/** Every release of an application, newest first. */
export function Releases({
  profile,
  application,
}: {
  profile: ViewProfile;
  application: Application;
}) {
  return (
    <List
      pages={useReleases(profile, application)}
      label="releases"
      rowKey={({ id }) => id}
      group={({ time }) => day(time)}
      empty={
        <Empty
          icon="shippingbox"
          title="No releases yet"
          detail="Each deployment keeps the images it ran as a release you can promote."
        />
      }
      row={(release) => (
        <Row
          title={name(release)}
          detail={clock(release.time)}
          {...state(release)}
          hint="Shows service images and deployments"
          onPress={() => {
            router.push({
              pathname: "/profiles/[profile]/applications/[application]/release",
              params: { profile: profile.id, application: application.id, release: release.id },
            });
          }}
        />
      )}
    />
  );
}

/** One release: its images, where it ran, and where it can go next. */
export function ReleaseDetail({
  profile,
  application,
  id,
}: {
  profile: ViewProfile;
  application: Application;
  id: string;
}) {
  const { items } = useReleases(profile, application);
  if (items === undefined) return <Loading label="release" />;
  const release = items.find((item) => item.id === id);
  if (release === undefined) return <Unavailable />;
  const targets = application.environments.filter(
    (env) => env.source.type === "promoted" && !env.delete_intent && env.kind?.type !== "preview",
  );
  return (
    <>
      <Section>
        <Row title="Images" {...state(release)} />
        <Row title="Created" value={dateTime(release.time)} />
        {typeof release.commit === "string" ? (
          <Row title="Commit" code detail={release.commit} />
        ) : null}
        <Row title="Release" code detail={release.id} />
      </Section>
      {targets.length === 0 ? null : (
        <Section
          title="Promote"
          footer="Checks the release against the environment first. Nothing deploys until you confirm."
        >
          {targets.map((env) => (
            <Row
              key={env.id}
              title={env.name}
              icon="arrow.up.circle"
              onPress={() => {
                reviewPromotion(profile.id, env, id);
              }}
            />
          ))}
        </Section>
      )}
      <Section title="Services">
        {release.images.map(({ name, image, source }) => (
          <Row key={name} title={name} code detail={`${source}\n${image}`} />
        ))}
      </Section>
      {release.destinations.length === 0 ? null : (
        <Section title="Deployments">
          {release.destinations.map(({ environment_id, deployment_id, origin, created_at_ms }) => {
            const env = application.environments.find((item) => item.id === environment_id);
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
                detail={dateTime(created_at_ms)}
                {...(env !== undefined && validDeploymentId(deployment_id)
                  ? deploymentLink(profile.id, application.id, env.id, deployment_id)
                  : {})}
              />
            );
          })}
        </Section>
      )}
    </>
  );
}

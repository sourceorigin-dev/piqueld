import { settle, type Schemas } from "@piqueld/client";
import { Alert, Linking } from "react-native";

import { Shown, useRead } from "./browse.tsx";
import { running } from "./deploymentStatus.ts";
import type { EnvironmentProps } from "./environment.tsx";
import { sampleRuntime } from "./sample.ts";
import { envelope, resourceFailure } from "./session.ts";
import type { Tone } from "./theme.ts";
import { Row, Section, size } from "./ui.tsx";

export type Snapshot = Pick<
  Schemas["EnvironmentDetailView"],
  "observed" | "diagnostics" | "release" | "urls" | "links" | "volumes"
>;

/** Read what runs in an environment now, more often while it changes. */
export function useRuntime({
  profile,
  environment,
}: Pick<EnvironmentProps, "profile" | "environment">) {
  return useRead<Snapshot>({
    profile,
    resource: `runtime/${environment.id}`,
    interval: () => (running(environment).tone === "pending" ? 4000 : 20_000),
    sample: () => sampleRuntime(environment),
    load: async (client, signal) => {
      const result = await settle(
        client.GET("/api/v1/environments/{id}/detail", {
          params: { path: { id: environment.id } },
          signal,
        }),
      );
      if (!result.ok) throw resourceFailure(result.failure);
      const data = envelope(result.data);
      if (
        data?.environment.id !== environment.id ||
        data.environment.application_id !== environment.application_id ||
        data.status.environment_id !== environment.id ||
        !Array.isArray(data.observed.services) ||
        !Array.isArray(data.diagnostics)
      )
        throw new Error("The dashboard returned an unexpected environment.");
      const { observed, diagnostics, release, urls, links, volumes } = data;
      return {
        observed,
        diagnostics,
        release: release ?? null,
        urls: urls ?? null,
        links: links ?? null,
        volumes: volumes ?? null,
      };
    },
  });
}

const convergence: Record<Schemas["Convergence"], Tone> = {
  converged: "ok",
  updating: "pending",
  degraded: "warn",
  failed: "bad",
};

function sourceName({ source, kind }: Schemas["EnvironmentSummary"]) {
  if (kind?.type === "preview") return `Preview of ${kind.branch}`;
  switch (source.type) {
    case "saved":
      return "Saved configuration";
    case "branch":
      return `Branch ${source.branch}`;
    case "promoted":
      return `Promoted from ${source.environment}`;
  }
}

/** An image without its registry and digest, such as `api:5`. */
function imageName(image: string) {
  return (image.split("@", 1)[0] ?? image).split("/").at(-1) ?? image;
}

/** The first address a browser can open. */
export function site({ urls }: Snapshot) {
  return urls?.find(
    ({ url, state }) => state === "ready" && url.startsWith("https://") && !url.includes("*"),
  )?.url;
}

export function openSite(url: string) {
  void Linking.openURL(url).catch(() => {
    Alert.alert("Couldn’t open the site", url);
  });
}

/** What is wrong, which services run, and where they answer. */
export function Services({
  snapshot: { diagnostics, observed, urls },
  live,
  openLogs,
}: {
  snapshot: Snapshot;
  /** Whether the routes lead somewhere, which the sample’s don’t. */
  live: boolean;
  openLogs: (service: string) => void;
}) {
  return (
    <>
      {diagnostics.length === 0 ? null : (
        <Section title="Problems">
          {diagnostics.map(({ code, message }, i) => (
            <Row key={i} title={message} code detail={code} />
          ))}
        </Section>
      )}
      <Section title="Services">
        {observed.services.length === 0 ? <Row title="Nothing is running" /> : null}
        {observed.services.map((service) => (
          <Row
            key={service.name}
            hint="Opens this service’s logs"
            onPress={() => {
              openLogs(service.name);
            }}
            title={service.name}
            value={`${String(service.healthy_replicas)} of ${String(service.desired_replicas)}`}
            tone={convergence[service.convergence]}
            detail={[
              typeof service.image === "string" ? imageName(service.image) : null,
              ...service.diagnostics.map((item) => item.message),
            ]
              .filter(Boolean)
              .join("\n")}
          />
        ))}
      </Section>
      {urls === null || urls === undefined || urls.length === 0 ? null : (
        <Section title="Addresses">
          {urls.map((route, i) => (
            <Row
              key={i}
              title={route.url.replace(/^https:\/\//, "")}
              {...(route.state === "ready" ? {} : { value: "Pending", tone: "warn" as const })}
              detail={[
                `${route.visibility === "public" ? "Public" : "Private"}, ${"service" in route ? `to ${route.service} on port ${String(route.port)}` : "redirects"}`,
                ...route.pending.map((item) =>
                  item.condition === "https" ? item.message : `Waiting for ${item.condition}`,
                ),
              ].join("\n")}
              {...(live && route.url.startsWith("https://") && !route.url.includes("*")
                ? {
                    hint: "Opens this address in your browser",
                    onPress: () => {
                      openSite(route.url);
                    },
                  }
                : {})}
            />
          ))}
        </Section>
      )}
    </>
  );
}

/** What an environment runs from and is attached to: its release, volumes and private links. */
export function Details(props: EnvironmentProps) {
  return (
    <Shown reply={useRuntime(props)} label="release, volumes and links">
      {({ observed, release, volumes, links }) => (
        <>
          <Section title="Release">
            <Row title="Source" value={sourceName(props.environment)} />
            <Row title="Current release" code detail={release ?? "None"} />
            <Row title="Networks" value={String(observed.network_count)} />
          </Section>
          <Section title="Volumes">
            {volumes === null || volumes === undefined ? (
              <Row title="Volumes" value={String(observed.volume_count)} />
            ) : volumes.length === 0 ? (
              <Row title="No volumes" />
            ) : (
              volumes.map((volume) => (
                <Row
                  key={volume.id}
                  title={volume.binding?.name ?? volume.docker_name}
                  value={
                    typeof volume.size_bytes !== "number" ? "Size unknown" : size(volume.size_bytes)
                  }
                  detail={volume.state}
                />
              ))
            )}
          </Section>
          {links === null || links === undefined || links.imports.length === 0 ? null : (
            <Section title="Connects to">
              {links.imports.map((item) => (
                <Row
                  key={item.alias}
                  title={item.alias}
                  detail={`${item.application} / ${item.environment} / ${item.service}`}
                  value={item.state}
                  tone={item.state === "connected" ? "ok" : "warn"}
                />
              ))}
            </Section>
          )}
          {links === null || links === undefined || links.importers.length === 0 ? null : (
            <Section title="Used by">
              {links.importers.map((item, i) => (
                <Row
                  key={i}
                  title={`${item.application} / ${item.environment}`}
                  value={item.service}
                />
              ))}
            </Section>
          )}
        </>
      )}
    </Shown>
  );
}

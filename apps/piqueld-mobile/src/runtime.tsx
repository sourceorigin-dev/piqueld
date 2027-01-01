import { settle, type Schemas } from "@piqueld/client";
import { Alert, Linking } from "react-native";

import type { ReactNode } from "react";
import { Read } from "./browse.tsx";
import type { ViewProfile } from "./profileScreen.tsx";
import { sampleRuntime } from "./sample.ts";
import { envelope, resourceFailure } from "./session.ts";
import type { Tone } from "./theme.ts";
import { Row, Section, size } from "./ui.tsx";

export interface EnvironmentProps {
  profile: ViewProfile;
  environment: Schemas["EnvironmentSummary"];
}

export type Snapshot = Pick<
  Schemas["EnvironmentDetailView"],
  "observed" | "diagnostics" | "release" | "urls" | "links" | "volumes"
>;

interface ServiceLink {
  openLogs: (service: string) => void;
}

export function Runtime({ profile, environment, openLogs }: EnvironmentProps & ServiceLink) {
  return (
    <RuntimeReader profile={profile} environment={environment}>
      {(snapshot) => (
        <Details
          openLogs={openLogs}
          snapshot={snapshot}
          live={profile.origin !== undefined}
          environment={environment}
        />
      )}
    </RuntimeReader>
  );
}

export function RuntimeReader({
  profile,
  environment,
  children,
}: EnvironmentProps & { children: (snapshot: Snapshot) => ReactNode }) {
  return (
    <Read<Snapshot>
      profile={profile}
      label="runtime"
      resource={`runtime/${environment.id}`}
      sample={() => sampleRuntime(environment)}
      load={async (client, signal) => {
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
      }}
    >
      {children}
    </Read>
  );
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

function Details({
  openLogs,
  snapshot,
  live,
  environment,
}: {
  snapshot: Snapshot;
  live: boolean;
  environment: Schemas["EnvironmentSummary"];
} & ServiceLink) {
  const { observed, diagnostics, urls, links, volumes, release } = snapshot;
  return (
    <>
      {diagnostics.length === 0 ? null : (
        <Section title="Diagnostics">
          {diagnostics.map(({ code, message }, i) => (
            <Row key={i} title={code} detail={message} />
          ))}
        </Section>
      )}
      <Section title="Observed services">
        {observed.services.length === 0 ? <Row title="No services observed" /> : null}
        {observed.services.map((service) => (
          <Row
            key={service.name}
            hint="Reads logs from this service"
            onPress={() => {
              openLogs(service.name);
            }}
            title={service.name}
            value={`${String(service.healthy_replicas)}/${String(service.desired_replicas)} healthy`}
            tone={convergence[service.convergence]}
            detail={[
              `${String(service.observed_replicas)} observed, ${service.convergence}`,
              service.image,
              ...service.diagnostics.map((item) => item.message),
            ]
              .filter(Boolean)
              .join("\n")}
          />
        ))}
      </Section>
      {urls === null || urls === undefined ? null : (
        <Section title="Routes">
          {urls.length === 0 ? <Row title="No routes" /> : null}
          {urls.map((route, i) => (
            <Row
              key={i}
              title={route.url}
              value={route.state === "ready" ? "Ready" : "Pending"}
              tone={route.state === "ready" ? "ok" : "warn"}
              detail={[
                `${route.visibility === "public" ? "Public" : "Private"} • ${"service" in route ? `${route.service}:${String(route.port)}` : "Redirect"}`,
                ...route.pending.map((item) =>
                  item.condition === "https" ? item.message : `Waiting for ${item.condition}`,
                ),
              ].join("\n")}
              {...(live && route.url.startsWith("https://") && !route.url.includes("*")
                ? {
                    hint: "Opens this HTTPS route in your browser",
                    onPress: () => {
                      void Linking.openURL(route.url).catch(() => {
                        Alert.alert("Couldn’t open route", route.url);
                      });
                    },
                  }
                : {})}
            />
          ))}
        </Section>
      )}
      <Section title="Release">
        <Row title={sourceName(environment)} detail={release ?? "No current release"} />
        <Row title="Networks" value={String(observed.network_count)} />
        <Row title="Volumes" value={String(observed.volume_count)} />
        {volumes?.map((volume) => (
          <Row
            key={volume.id}
            title={volume.binding?.name ?? volume.docker_name}
            value={typeof volume.size_bytes !== "number" ? "Size unknown" : size(volume.size_bytes)}
            detail={volume.state}
          />
        ))}
      </Section>
      {links === null ||
      links === undefined ||
      (links.imports.length === 0 && links.importers.length === 0) ? null : (
        <Section title="Private links">
          {links.imports.map((item) => (
            <Row
              key={item.alias}
              title={item.alias}
              detail={`${item.application} / ${item.environment} / ${item.service}`}
              value={item.state}
              tone={item.state === "connected" ? "ok" : "warn"}
            />
          ))}
          {links.importers.map((item, i) => (
            <Row
              key={i}
              title={item.service}
              detail={`Used by ${item.application} / ${item.environment}`}
            />
          ))}
        </Section>
      )}
    </>
  );
}

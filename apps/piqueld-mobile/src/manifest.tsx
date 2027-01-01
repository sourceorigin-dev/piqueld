import { useState, type ReactNode } from "react";
import { snapshot, type Detail } from "./deployments.ts";
import { router } from "expo-router";
import { settle, type Schemas } from "@piqueld/client";

import { capturedFields, CapturedFields } from "./captured.tsx";
import { GitSource } from "./gitSource.tsx";
import { ServiceEditor } from "./serviceEditor.tsx";

import { permitted } from "./commands.ts";
import { Read } from "./browse.tsx";
import type { ViewProfile } from "./profileScreen.tsx";
import { sampleManifest } from "./sample.ts";
import { envelope, resourceFailure } from "./session.ts";
import { Row, Section, size } from "./ui.tsx";

interface Item {
  title: string;
  detail: string;
  value?: string;
}

export interface Service extends Item {
  limits?: Schemas["ResourceLimits"];
  rollout?: Schemas["Rollout"];
  replicas?: number;
  image?: string;
}

export interface Saved {
  generation: number;
  source: string;
  repository?: Schemas["RepositoryManifest"];
  checked?: string;
  services: Service[];
  jobs: Item[];
  volumes: string[];
  routes: Item[];
  drift: Item[];
  policies?: Record<string, Pick<Schemas["EnvironmentConfig"], "visibility" | "rollback">>;
}

function describe(service: Schemas["Service"] | Schemas["ValidatedService"]): Service {
  const { name, source, healthcheck, replicas, depends_on, resources } = service;
  const image =
    source.type === "image"
      ? source.image
      : source.repository === "self"
        ? "Build from manifest repository"
        : `Build from ${source.repository.branch}`;
  const probe =
    healthcheck?.type === "http"
      ? `HTTP check on port ${String(healthcheck.port)}`
      : healthcheck?.type === "command"
        ? "Command check"
        : "No health check";
  return {
    title: name,
    ...(resources === undefined || resources === null ? {} : { limits: resources }),
    ...(service.rollout === undefined ? {} : { rollout: service.rollout }),
    ...(typeof replicas === "number" ? { replicas } : {}),
    ...(source.type === "image" && !source.image.includes("${{") ? { image: source.image } : {}),
    value: `${String(replicas)} ${replicas === 1 ? "replica" : "replicas"}`,
    detail: [
      image,
      probe,
      depends_on !== undefined && depends_on.length > 0
        ? `Depends on ${depends_on.join(", ")}`
        : null,
      typeof resources?.cpu_millis === "number" ? `${String(resources.cpu_millis)} mCPU` : null,
      typeof resources?.memory_bytes === "number" ? size(resources.memory_bytes) : null,
    ]
      .filter(Boolean)
      .join("\n"),
  };
}

/** Keep the saved topology without commands, file contents or variable values. */
function summary(
  view: Pick<Schemas["ApplicationView"], "generation" | "drift" | "sync_check"> & {
    application: Schemas["ApplicationTemplate"] | Schemas["NormalizedApplication"];
  },
): Saved {
  const spec: Partial<Schemas["ApplicationSpec"]> | Schemas["ValidatedSpec"] =
    view.application.spec;
  const repo = spec.manifest;
  const check = view.sync_check;

  return {
    generation: view.generation,
    policies: Object.fromEntries(
      Object.entries("environments" in spec ? (spec.environments ?? {}) : {}).map(
        ([name, config]) => [name, { visibility: config.visibility, rollback: config.rollback }],
      ),
    ),
    source:
      repo === null || repo === undefined
        ? "Saved on daemon"
        : `${repo.repository.branch} • ${repo.path}${typeof repo.repository.commit !== "string" ? "" : `\nPinned to ${repo.repository.commit}`}`,
    ...(repo === null || repo === undefined ? {} : { repository: repo }),
    ...(check === null || check === undefined
      ? {}
      : {
          checked: `${typeof check.error !== "string" ? "Checked" : "Check failed"} ${new Date(check.checked_at_ms).toLocaleString()}`,
        }),
    services: (spec.services ?? []).map(describe),
    jobs: (spec.jobs ?? []).map((job) => ({
      title: job.name,
      value: `${String(job.timeout_seconds)}s timeout`,
      detail: `${job.service}${job.stop_service === true ? " • stops service first" : ""}`,
    })),
    volumes: (spec.volumes ?? []).map((volume) => volume.name),
    routes: (spec.routes ?? []).map((route) => ({
      title: route.hostname,
      detail:
        !("service" in route) || typeof route.service !== "string"
          ? "Redirect"
          : `${route.service} • port ${String(route.port)}`,
      ...(route.visibility === undefined ? {} : { value: route.visibility }),
    })),
    drift: (view.drift ?? []).map((item) => ({
      title: item.environment,
      detail: {
        create: "To be created",
        source: "Different source",
        sync: "Different sync setting",
        undeclared: "No longer declared",
        delete: "Marked for deletion",
      }[item.change],
    })),
  };
}

interface App {
  profile: ViewProfile;
  application: Schemas["ApplicationSummary"];
}
export function SavedManifest({
  profile,
  application,
  children,
}: App & { children: (saved: Saved) => ReactNode }) {
  return (
    <Read<Saved>
      profile={profile}
      sensitive
      resource={`manifest/${application.id}/${String(application.generation)}`}
      label="saved manifest"
      sample={() => sampleManifest(application)}
      load={async (client, signal) => {
        const result = await settle(
          client.GET("/api/v1/applications/{id}", {
            signal,
            params: { path: { id: application.id } },
          }),
        );
        if (!result.ok) throw resourceFailure(result.failure);
        const data = envelope(result.data);
        if (
          data?.application.id !== application.id ||
          !Array.isArray(data.application.spec.services)
        )
          throw new Error("The dashboard returned an unexpected manifest.");
        return summary(data);
      }}
    >
      {children}
    </Read>
  );
}

export function Manifest({ profile, application }: App) {
  return (
    <SavedManifest profile={profile} application={application}>
      {(saved) => (
        <>
          <Section footer="Saved configuration. Check Runtime to see what is running.">
            <Row
              title={`Revision ${String(saved.generation)}`}
              detail={saved.source}
              icon="doc.text"
            />
            {!application.delete_intent &&
            (profile.origin === undefined || permitted(profile, application.id, "apps:write")) ? (
              <Row
                title="Edit TOML"
                icon="square.and.pencil"
                onPress={() => {
                  router.push({
                    pathname: "/profiles/[profile]/editor",
                    params: { profile: profile.id, application: application.id },
                  });
                }}
              />
            ) : null}
            <GitSource
              key={saved.generation}
              profile={profile}
              application={application}
              saved={saved}
            />
          </Section>
          <Items title="Environment differences" rows={saved.drift} />
          <Services profile={profile} application={application} saved={saved} />
          <Resources saved={saved} />
        </>
      )}
    </SavedManifest>
  );
}

function Items({ title, rows }: { title: string; rows: Item[] }) {
  if (rows.length === 0) return null;
  return (
    <Section title={title}>
      {rows.map((row, i) => (
        <Row key={i} {...row} />
      ))}
    </Section>
  );
}

function Services({
  profile,
  application,
  saved,
}: {
  profile: ViewProfile;
  application: Schemas["ApplicationSummary"];
  saved: Saved;
}) {
  const editable =
    !application.delete_intent &&
    application.generation === saved.generation &&
    (profile.origin === undefined || permitted(profile, application.id, "apps:write"));
  return (
    <Section title="Services">
      {saved.services.map((service) =>
        editable ? (
          <ServiceEditor
            key={JSON.stringify([service.title, saved.generation])}
            service={service}
            profile={profile}
            application={application}
          />
        ) : (
          <Row
            key={service.title}
            title={service.title}
            detail={service.detail}
            value={service.value ?? ""}
          />
        ),
      )}
    </Section>
  );
}

function Resources({ saved }: { saved: Saved }) {
  return (
    <>
      <Items title="Before rollout" rows={saved.jobs} />
      <Items title="Routes" rows={saved.routes} />
      {saved.volumes.length === 0 ? null : (
        <Section title="Volumes">
          <Row title={saved.volumes.join("\n")} />
        </Section>
      )}
    </>
  );
}

export function Captured({
  profile,
  application,
  detail,
}: {
  profile: ViewProfile;
  application: Schemas["ApplicationSummary"];
  detail: Detail;
}) {
  const [open, toggle] = useState(false);
  const { id, environment_id, generation } = detail.operation;
  return (
    <>
      <Section>
        <Row
          title="Captured configuration"
          icon="doc.text"
          detail={`Revision ${String(generation)} • Read only`}
          expanded={open}
          onPress={() => {
            toggle(!open);
          }}
        />
      </Section>
      {open ? (
        <Read
          profile={profile}
          sensitive
          resource={"snapshot/" + environment_id + "/" + id}
          label="captured configuration"
          sample={() => {
            const saved = { ...sampleManifest(application), generation };
            return {
              saved,
              rendered: true,
              fields: capturedFields(
                saved.services.map((service) => ({
                  name: service.title,
                  replicas: service.replicas ?? 1,
                  receives_telemetry: false,
                  source: { type: "image", image: service.image ?? "example" },
                  command: ["/app/" + service.title],
                  environment: { PORT: "8080" },
                  healthcheck: {
                    type: "http",
                    port: 8080,
                    path: "/health",
                    interval_seconds: 10,
                    timeout_seconds: 3,
                    retries: 3,
                    start_period_seconds: 5,
                  },
                })),
                saved.jobs.map((job) => ({
                  name: job.title,
                  service: "api",
                  timeout_seconds: 120,
                  command: ["/app/migrate"],
                  run: "before-rollout",
                  stop_service: false,
                })),
                { region: "eu-west", workers: 3 },
                [],
              ),
            };
          }}
          load={async (client, signal) => {
            const data = await snapshot(client, signal, environment_id, id);
            const captured = data.application ?? data.template;
            if (captured.id !== application.id || data.operation.generation !== generation)
              throw new Error("The snapshot doesn’t match this application and revision.");
            return {
              saved: summary({ application: captured, generation }),
              fields: capturedFields(
                captured.spec.services,
                captured.spec.jobs ?? [],
                data.variables,
                data.warnings,
              ),
              rendered: data.application !== undefined && data.application !== null,
            };
          }}
        >
          {({ saved, rendered, fields }) => (
            <>
              <Section
                footer={
                  rendered
                    ? "Rendered for this deployment. The saved manifest may have changed."
                    : "Captured template. The repository manifest has not been fetched."
                }
              >
                <Row title="Source" detail={saved.source} />
              </Section>
              <Items title="Services" rows={saved.services} />
              <Resources saved={saved} />
              <CapturedFields data={fields} />
            </>
          )}
        </Read>
      ) : null}
    </>
  );
}

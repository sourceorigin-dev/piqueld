import type { ReactNode } from "react";
import { snapshot, type Detail } from "./deployments.ts";
import { settle, type Schemas } from "@piqueld/client";

import { capturedFields, CapturedFields } from "./captured.tsx";
import { useOriginal } from "./drafts.tsx";
import { GeneratedSecrets } from "./generated.tsx";
import { GitSource } from "./gitSource.tsx";
import { NewService, ServiceEditor } from "./serviceEditor.tsx";

import { permitted } from "./commands.ts";
import { NEW, Read, Unavailable, useItem } from "./browse.tsx";
import type { Configured, PartProps } from "./config.tsx";
import { Jobs } from "./jobs.tsx";
import { Exports, Imports } from "./links.tsx";
import type { ViewProfile } from "./profileScreen.tsx";
import { Routes } from "./routes.tsx";
import { sampleManifest } from "./sample.ts";
import { envelope, resourceFailure } from "./session.ts";
import { since } from "./time.ts";
import { Button, Row, Section, size } from "./ui.tsx";
import { Variables } from "./variables.tsx";
import { Volumes } from "./volumes.tsx";

interface Item {
  title: string;
  detail: string;
  value?: string;
}

export interface Service extends Item {
  replicas?: number;
  image?: string;
}

export interface Saved {
  generation: number;
  /** The configuration as saved, for the forms that edit it. */
  spec: Configured["spec"];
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
): Omit<Saved, "spec"> {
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
        : `${repo.path} on ${repo.repository.branch}${typeof repo.repository.commit !== "string" ? "" : `\nPinned to ${repo.repository.commit}`}`,
    ...(repo === null || repo === undefined ? {} : { repository: repo }),
    ...(check === null || check === undefined
      ? {}
      : {
          checked: `${typeof check.error !== "string" ? "Checked" : "Check failed"} ${since(check.checked_at_ms)}`,
        }),
    services: (spec.services ?? []).map(describe),
    jobs: (spec.jobs ?? []).map((job) => ({
      title: job.name,
      value: `${String(job.timeout_seconds)}s timeout`,
      detail: `${job.service}${job.stop_service === true ? ", which stops first" : ""}`,
    })),
    volumes: (spec.volumes ?? []).map((volume) => volume.name),
    routes: (spec.routes ?? []).map((route) => ({
      title: route.hostname,
      detail:
        !("service" in route) || typeof route.service !== "string"
          ? "Redirect"
          : `${route.service}, port ${String(route.port)}`,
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
  application: latest,
  children,
}: App & { children: (saved: Saved, application: App["application"]) => ReactNode }) {
  const application = useOriginal(latest);
  return (
    <Read<Saved>
      profile={profile}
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
        return { ...summary(data), spec: data.application.spec };
      }}
    >
      {(saved, current) => {
        const generation = Math.max(latest.generation, current.generation);
        return (
          <>
            {saved.generation === application.generation && saved.generation < generation && (
              <Section>
                <Row
                  title="The manifest changed"
                  detail={`You edited revision ${String(saved.generation)}. Go back and reopen the form to review revision ${String(generation)}.`}
                />
              </Section>
            )}
            {children(saved, application)}
          </>
        );
      }}
    </Read>
  );
}

/** The item of this screen that is the repository. No service has this name. */
const REPOSITORY = "@repository";

/** The parts of the configuration beside the services, by the item that stands for each. */
const parts = {
  "@jobs": Jobs,
  "@routes": Routes,
  "@variables": Variables,
  "@secrets": GeneratedSecrets,
  "@volumes": Volumes,
  "@exports": Exports,
  "@imports": Imports,
} satisfies Record<string, (props: PartProps) => ReactNode>;

/** The saved configuration, or the service or repository that is open. */
export function Manifest({ profile, application: latest }: App) {
  const { item, open } = useItem();
  return (
    <SavedManifest profile={profile} application={latest}>
      {(saved, application) => {
        const editable =
          !application.delete_intent &&
          application.generation === saved.generation &&
          (profile.origin === undefined || permitted(profile, application.id, "apps:write"));
        if (item === REPOSITORY)
          return editable ? (
            <GitSource
              key={saved.generation}
              profile={profile}
              application={application}
              saved={saved}
            />
          ) : (
            <Unavailable />
          );
        const context = { profile, application, spec: saved.spec };
        if (item !== undefined && !editable) return <Unavailable />;
        if (item === NEW) return <NewService {...context} />;
        if (item !== undefined) {
          const [path = "", ...at] = item.split("/");
          const Part = parts[path as keyof typeof parts] as
            ((props: PartProps) => ReactNode) | undefined;
          if (Part !== undefined)
            return <Part key={saved.generation} {...context} editable path={path} at={at} />;
          const service = saved.services.find(({ title }) => title === path);
          return service === undefined ? (
            <Unavailable />
          ) : (
            <ServiceEditor
              key={saved.generation}
              {...context}
              editable
              path={path}
              at={at}
              service={service}
            />
          );
        }
        const { repository } = saved;
        return (
          <>
            <Section footer="What the next deployment uses. An environment can be running something older.">
              <Row title={`Revision ${String(saved.generation)}`} icon="doc.text" />
              {repository !== undefined || editable ? (
                <Row
                  title={repository?.repository.url ?? "Connect a Git repository"}
                  icon="arrow.triangle.branch"
                  {...(repository === undefined
                    ? { detail: "Deploy the manifest in a repository" }
                    : { detail: [saved.source, saved.checked].filter(Boolean).join("\n") })}
                  {...(editable
                    ? {
                        onPress: () => {
                          open(REPOSITORY);
                        },
                      }
                    : {})}
                />
              ) : null}
            </Section>
            <Items title="Environments that differ" rows={saved.drift} />
            <Section title="Services">
              {saved.services.map(({ title, detail, value = "" }) => (
                <Row
                  key={title}
                  title={title}
                  detail={detail}
                  value={value}
                  {...(editable
                    ? {
                        onPress: () => {
                          open(title);
                        },
                      }
                    : {})}
                />
              ))}
              {editable ? (
                <Button
                  title="Add service"
                  onPress={() => {
                    open(NEW);
                  }}
                />
              ) : null}
            </Section>
            {Object.entries(parts).map(([path, Part]) => (
              <Part key={path} {...context} editable={editable} path={path} at={[]} />
            ))}
          </>
        );
      }}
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

function Resources({ saved }: { saved: Omit<Saved, "spec"> }) {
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
  const { id, environment_id, generation } = detail.operation;
  return (
    <Read
      profile={profile}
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
  );
}

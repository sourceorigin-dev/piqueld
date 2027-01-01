import type { Schemas } from "@piqueld/client";

import { Editor } from "./integration.tsx";
import { Row, Section } from "./ui.tsx";

type Service = Schemas["Service"] | Schemas["ValidatedService"];
type Job = Schemas["Job"] | Schemas["ValidatedJob"];
type Fields = { title: string; detail: string }[];

function values(entries: Record<string, Schemas["VariableValue"]> = {}) {
  return Object.entries(entries).map(([title, value]) => ({ title, detail: String(value) }));
}

function processFields(task: Service | Job) {
  const fields: Fields = [];
  if (task.command !== undefined && task.command.length > 0)
    fields.push({ title: "Command", detail: task.command.join("\n") });
  if ("arguments" in task && task.arguments.length > 0)
    fields.push({ title: "Arguments", detail: task.arguments.join("\n") });
  if (task.secrets !== undefined && task.secrets.length > 0)
    fields.push({
      title: "Secret files",
      detail: task.secrets.map(({ name, target }) => name + " → " + target).join("\n"),
    });
  return fields;
}

function serviceFields(service: Service) {
  const { source, rollout, mounts, files, healthcheck: probe } = service;
  const fields = processFields(service);
  if (source.type === "git") {
    const { repository, build } = source;
    fields.unshift(
      {
        title: "Repository",
        detail:
          repository === "self"
            ? "Manifest repository"
            : [repository.url, repository.branch, repository.commit].filter(Boolean).join("\n"),
      },
      {
        title: "Build",
        detail: [build.dockerfile, "Context: " + build.context, build.target]
          .filter(Boolean)
          .join("\n"),
      },
    );
    for (const entry of values(build.args))
      fields.push({ ...entry, title: "Build argument • " + entry.title });
  }
  if (mounts !== undefined && mounts.length > 0)
    fields.push({
      title: "Mounts",
      detail: mounts
        .map((m) => m.volume + " → " + m.target + (m.read_only ? " (read only)" : ""))
        .join("\n"),
    });
  if (files !== undefined && files.length > 0)
    fields.push({
      title: "Files",
      detail: files
        .map((f) => ("path" in f ? f.path : "Inline file") + " → " + f.target)
        .join("\n"),
    });
  fields.push({
    title: "Rollout",
    detail:
      (rollout?.order ?? "Order from mounts") +
      " • Monitor " +
      String(rollout?.monitor_seconds ?? 30) +
      "s",
  });
  if (probe !== undefined && probe !== null)
    fields.push({
      title: "Health check",
      detail: [
        probe.type === "http"
          ? "HTTP :" + String(probe.port) + probe.path
          : probe.command.join(" "),
        "Every " +
          String(probe.interval_seconds) +
          "s • Timeout " +
          String(probe.timeout_seconds) +
          "s",
        probe.start_period_seconds === undefined
          ? null
          : "Start period " + String(probe.start_period_seconds) + "s",
        probe.retries === undefined ? null : "Retries " + String(probe.retries),
      ]
        .filter(Boolean)
        .join("\n"),
    });
  if (service.receives_telemetry === true)
    fields.push({ title: "Telemetry", detail: "Receives installation telemetry when granted" });
  return fields;
}

export function capturedFields(
  services: Service[],
  jobs: Job[],
  variables: Schemas["DeploymentView"]["variables"],
  warnings: Schemas["DeploymentView"]["warnings"],
) {
  const groups = [
    ...services.map((service) => ({
      title: service.name,
      detail: "Service configuration",
      fields: serviceFields(service),
      environment: values(service.environment),
    })),
    ...jobs.map((job) => ({
      title: job.name,
      detail: "Run before rollout on " + job.service,
      fields: processFields(job),
      environment: values(job.environment),
    })),
  ];
  return { groups, variables: values(variables), warnings: warnings ?? [] };
}

function Rows({ entries }: { entries: Fields }) {
  return entries.map(({ title, detail }) => (
    <Row key={title} title={title} detail={detail === "" ? "(empty)" : detail} />
  ));
}

export function CapturedFields({ data }: { data: ReturnType<typeof capturedFields> }) {
  return (
    <>
      {data.warnings.length > 0 && (
        <Section title="Warnings">
          {data.warnings.map(({ code, message }, i) => (
            <Row
              key={i}
              title={code}
              detail={message}
              icon="exclamationmark.triangle.fill"
              tone="warn"
            />
          ))}
        </Section>
      )}
      <Section
        title="Release snapshot"
        footer="Commands and environment values can contain private information. Secret mounts show names and paths only."
      >
        {data.variables.length > 0 && (
          <Editor title="Variables" detail="Show values used by this deployment">
            <Rows entries={data.variables} />
          </Editor>
        )}
        {data.groups.map(({ title, detail, fields, environment }) => (
          <Editor key={detail + "/" + title} title={title} detail={detail}>
            <Rows entries={fields} />
            {environment.length > 0 && (
              <Editor title="Environment" detail="Show variable values">
                <Rows entries={environment} />
              </Editor>
            )}
          </Editor>
        ))}
        {data.groups.length === 0 && data.variables.length === 0 && (
          <Row title="No services, jobs or variables captured" />
        )}
      </Section>
    </>
  );
}

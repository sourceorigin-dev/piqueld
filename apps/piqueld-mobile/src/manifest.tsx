import { router } from "expo-router";
import { settle, type Schemas } from "@piqueld/client";

import { ActionSheetIOS, Alert } from "react-native";

import { useChange } from "./change.ts";
import { permitted, saveService } from "./commands.ts";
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

interface Service extends Item {
  replicas?: number;
  image?: string;
}

export interface Saved {
  generation: number;
  source: string;
  sync?: string;
  services: Service[];
  jobs: Item[];
  volumes: string[];
  routes: Item[];
  drift: Item[];
}

function describe(service: Schemas["Service"]): Service {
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
function summary(view: Schemas["ApplicationView"]): Saved {
  const spec: Partial<Schemas["ApplicationSpec"]> = view.application.spec;
  const repo = spec.manifest;
  const check = view.sync_check;
  const sync = repo?.sync;
  return {
    generation: view.generation,
    source:
      repo === null || repo === undefined
        ? "Saved on daemon"
        : `${repo.repository.branch} • ${repo.path}${typeof repo.repository.commit !== "string" ? "" : `\nPinned to ${repo.repository.commit}`}`,
    ...(sync === undefined
      ? {}
      : {
          sync: [
            sync.mode === "poll"
              ? `Poll every ${String(sync.interval_seconds)}s`
              : sync.mode === "webhook"
                ? "Deploy on push"
                : "Sync off",
            check === undefined || check === null
              ? null
              : `${typeof check.error !== "string" ? "Checked" : "Check failed"} ${new Date(check.checked_at_ms).toLocaleString()}`,
          ]
            .filter(Boolean)
            .join("\n"),
        }),
    services: (spec.services ?? []).map(describe),
    jobs: (spec.jobs ?? []).map((job) => ({
      title: job.name,
      value: `${String(job.timeout_seconds)}s timeout`,
      detail: `${job.service}${job.stop_service ? " • stops service first" : ""}`,
    })),
    volumes: (spec.volumes ?? []).map((volume) => volume.name),
    routes: (spec.routes ?? []).map((route) => ({
      title: route.hostname,
      detail:
        typeof route.service !== "string"
          ? "Redirect"
          : `${route.service} • port ${String(route.port)}`,
      value: route.visibility,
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

export function Manifest({
  profile,
  application,
}: {
  profile: ViewProfile;
  application: Schemas["ApplicationSummary"];
}) {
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
            {saved.sync === undefined ? null : <Row title="Repository sync" detail={saved.sync} />}
          </Section>
          <Items title="Environment differences" rows={saved.drift} />
          <Services profile={profile} application={application} saved={saved} />
          <Items title="Before rollout" rows={saved.jobs} />
          <Items title="Routes" rows={saved.routes} />
          {saved.volumes.length === 0 ? null : (
            <Section title="Volumes">
              <Row title={saved.volumes.join("\n")} />
            </Section>
          )}
        </>
      )}
    </Read>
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
  const { send, pending, sample, identity } = useChange(profile);
  const writable =
    !pending &&
    !application.delete_intent &&
    application.generation === saved.generation &&
    (sample || permitted(profile, application.id, "apps:write"));
  function edit(service: string, previous: number | string) {
    const count = typeof previous === "number";
    Alert.prompt(
      count ? "Replica count" : "Container image",
      count ? "Enter a number from 1 to 100." : "Enter an image with its tag or digest.",
      [
        { text: "Cancel", style: "cancel" },
        {
          text: "Review",
          onPress: (input) => {
            const text = input?.trim() ?? "";
            if (count ? !/^(?:[1-9]\d?|100)$/.test(text) : text === "" || text.includes("${{")) {
              Alert.alert(count ? "Enter 1 to 100 replicas" : "Enter a literal image reference");
              return;
            }
            const value = count ? Number(text) : text;
            if (value === previous) return;
            Alert.alert(
              `Save ${application.name} / ${service}?`,
              `${identity}\nRevision ${String(saved.generation)}\n${count ? "Replicas" : "Image"}\n${String(previous)} → ${text}\n\nChanges the shared manifest. Running services stay as they are until deployment. A future Git update can replace this edit.`,
              sample
                ? [{ text: "Done" }]
                : [
                    { text: "Cancel", style: "cancel" },
                    {
                      text: "Save",
                      onPress: () => {
                        void send(
                          (client, current, key, signal) =>
                            saveService(client, current, application, service, value, key, signal),
                          (generation) => {
                            Alert.alert(
                              `Revision ${String(generation)} saved`,
                              "Open an environment to deploy it when ready.",
                            );
                          },
                        );
                      },
                    },
                  ],
            );
          },
        },
      ],
      "plain-text",
      String(previous),
      count ? "number-pad" : "url",
    );
  }
  return (
    <Section title="Services">
      {saved.services.map(({ replicas, image, ...row }) => {
        const options = [
          ...(replicas === undefined ? [] : [{ title: "Change replicas", value: replicas }]),
          ...(image === undefined ? [] : [{ title: "Change image", value: image }]),
        ];
        return (
          <Row
            key={row.title}
            {...row}
            {...(writable && options.length > 0
              ? {
                  hint: "Edit the saved service",
                  onPress: () => {
                    ActionSheetIOS.showActionSheetWithOptions(
                      {
                        title: row.title,
                        options: [...options.map((item) => item.title), "Cancel"],
                        cancelButtonIndex: options.length,
                      },
                      (i) => {
                        const option = options[i];
                        if (option !== undefined) edit(row.title, option.value);
                      },
                    );
                  },
                }
              : {})}
          />
        );
      })}
    </Section>
  );
}

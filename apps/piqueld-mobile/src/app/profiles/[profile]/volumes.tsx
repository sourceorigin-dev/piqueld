import { settle, type Schemas } from "@piqueld/client";
import { useState } from "react";
import { Alert } from "react-native";

import { Read, deploymentLink } from "../../../browse.tsx";
import { useChange } from "../../../change.ts";
import { permitted } from "../../../commands.ts";
import { Field, Row, Section, Button, size } from "../../../ui.tsx";
import { Menu, Search } from "../../../filters.tsx";
import { ProfileScreen, type ViewProfile } from "../../../profileScreen.tsx";
import { failure } from "../../../session.ts";

type Volume = Schemas["VolumeView"];
const choices = ["All", "Attached", "Detached"] as const;
const created_at_ms = Date.now() - 604800000;
const examples: Volume[] = [
  {
    id: "data-01",
    docker_name: "billing-db",
    pool: "local",
    state: "attached",
    size_bytes: 1930000000,
    created_at_ms,
    binding: {
      application: "billing",
      application_id: "app-billing",
      environment: "production",
      environment_id: "app-billing-production",
      name: "data",
    },
  },
  {
    id: "archive-02",
    docker_name: "store-archive",
    pool: "local",
    state: "detached",
    size_bytes: 5800000000,
    created_at_ms,
    detached_from: { application: "storefront", environment: "staging", name: "archive" },
  },
];
function source(volume: Volume) {
  const origin = volume.binding ?? volume.detached_from;
  return origin === undefined || origin === null
    ? volume.docker_name
    : [origin.application, origin.environment, origin.name].filter(Boolean).join(" / ");
}
export default function Volumes() {
  return <ProfileScreen content={Content} />;
}
function Content({ profile }: { profile: ViewProfile }) {
  const [filter, set] = useState<(typeof choices)[number]>("All");
  const [query, search] = useState("");
  const [selected, select] = useState<string>();
  return (
    <>
      <Menu label="Attachment" choices={choices} value={filter} onChange={set} />
      <Search value={query} onChange={search} label="Find a volume or environment" />
      <Read<Volume[]>
        profile={profile}
        label="volumes"
        resource="volumes"
        sample={() => examples}
        load={async (client, signal) => {
          const result = await settle(client.GET("/api/v1/volumes", { signal }));
          if (!result.ok) throw failure(result.failure);
          return result.data.data;
        }}
      >
        {(items) => {
          const rows = items.filter(
            (volume) =>
              (filter === "All" || volume.state === filter.toLowerCase()) &&
              [source(volume), volume.id, volume.docker_name]
                .join(" ")
                .toLowerCase()
                .includes(query.trim().toLowerCase()),
          );
          const item = rows.find((row) => row.id === selected);
          return (
            <>
              <Section title={`${String(rows.length)} ${rows.length === 1 ? "volume" : "volumes"}`}>
                {rows.length === 0 ? <Row title="No matching volumes" /> : null}
                {rows.map((volume) => (
                  <Row
                    key={volume.id}
                    title={source(volume)}
                    detail={volume.state === "detached" ? "Detached" : "Attached"}
                    value={
                      typeof volume.size_bytes === "number" ? size(volume.size_bytes) : "Unmeasured"
                    }
                    expanded={volume.id === selected}
                    onPress={() => {
                      select(volume.id === selected ? undefined : volume.id);
                    }}
                  />
                ))}
              </Section>
              {item === undefined ? null : <Detail key={item.id} volume={item} profile={profile} />}
            </>
          );
        }}
      </Read>
    </>
  );
}
function Detail({ volume, profile }: { volume: Volume; profile: ViewProfile }) {
  const { confirm, sample, pending } = useChange(profile);
  const [choice, choose] = useState("Select environment");
  const [input, type] = useState(volume.detached_from?.name ?? "");
  const name = input.trim();
  const targets = profile.applications.flatMap((app) =>
    app.delete_intent || (!sample && !permitted(profile, app.id, "apps:write"))
      ? []
      : app.environments
          .filter((env) => !env.delete_intent && env.kind?.type !== "preview")
          .map((env) => ({ label: `${app.name} / ${env.name}`, app, env })),
  );
  const target = targets.find((row) => row.label === choice);
  const { binding } = volume;
  const visible = profile.applications.some(
    (app) =>
      app.id === binding?.application_id &&
      app.environments.some((env) => env.id === binding.environment_id),
  );
  function change(destination: typeof target) {
    const verb = destination === undefined ? "Delete" : "Attach";
    const description =
      destination === undefined
        ? "Permanently erase the volume and all its data. This can’t be undone."
        : `Give ${destination.label} access to this data as ${name} from the next deployment.`;
    confirm(
      `${verb} volume?`,
      `${source(volume)}\n${volume.docker_name} • ${volume.id}\n${description}`,
      verb,
      true,
      async (client, current, _, signal) => {
        if (
          !permitted(current, undefined, "system:operate") ||
          !permitted(current, undefined, "system:read")
        )
          throw new Error("You need system:read and system:operate.");
        const params = { path: { volume: volume.id } };
        const before = await settle(client.GET("/api/v1/volumes/{volume}", { params, signal }));
        if (!before.ok) throw failure(before.failure);
        const fresh = before.data.data;
        if (
          fresh.state !== "detached" ||
          fresh.id !== volume.id ||
          fresh.docker_name !== volume.docker_name ||
          source(fresh) !== source(volume)
        )
          throw new Error("This volume changed. Review it again.");
        if (destination === undefined) {
          const result = await settle(
            client.DELETE("/api/v1/volumes/{volume}", { params, signal }),
          );
          if (!result.ok) throw failure(result.failure);
          if (!result.data.data) throw new Error("Couldn’t confirm deletion. Refresh the list.");
        } else {
          const { app, env } = destination;
          const now = current.applications.find((row) => row.id === app.id);
          if (
            !permitted(current, app.id, "apps:write") ||
            now?.generation !== app.generation ||
            now.name !== app.name ||
            now.delete_intent ||
            !now.environments.some(
              (row) =>
                row.id === env.id &&
                row.name === env.name &&
                !row.delete_intent &&
                row.kind?.type !== "preview",
            )
          )
            throw new Error("Check the destination and your write access.");
          const result = await settle(
            client.PUT("/api/v1/environments/{id}/volumes/{name}", {
              params: { path: { id: env.id, name } },
              body: { volume: volume.id },
              signal,
            }),
          );
          if (!result.ok) throw failure(result.failure);
          if (
            result.data.data.binding?.environment_id !== env.id ||
            result.data.data.id !== volume.id
          )
            throw new Error("Refresh to check the binding before deploying.");
        }
      },
      () => {
        Alert.alert(
          destination === undefined ? "Volume deleted" : "Volume attached",
          volume.docker_name,
        );
      },
    );
  }
  return (
    <>
      <Section title={volume.docker_name}>
        <Row title="Volume ID" detail={volume.id} />
        <Row title="Created" detail={new Date(volume.created_at_ms).toLocaleString()} />
        {typeof volume.measured_at_ms === "number" ? (
          <Row title="Last measured" detail={new Date(volume.measured_at_ms).toLocaleString()} />
        ) : null}
        {visible && binding !== undefined && binding !== null ? (
          <Row
            title="Open environment"
            {...deploymentLink(profile.id, binding.application_id, binding.environment_id)}
          />
        ) : null}
      </Section>
      {volume.state === "detached" &&
      (sample || permitted(profile, undefined, "system:operate")) ? (
        <>
          {targets.length > 0 ? (
            <Section
              title="Attach to environment"
              footer="Choose an unused volume name declared in the destination manifest."
            >
              <Menu
                label="Destination"
                value={choice}
                onChange={choose}
                choices={["Select environment", ...targets.map((row) => row.label)]}
              />
              <Field
                label="Volume name"
                placeholder="Volume name"
                autoCorrect={false}
                autoCapitalize="none"
                value={input}
                onChangeText={type}
              />
              <Button
                title="Review attachment"
                disabled={target === undefined || pending || name === ""}
                onPress={() => {
                  if (target !== undefined) change(target);
                }}
              />
            </Section>
          ) : null}
          <Section>
            <Button
              title="Delete volume"
              destructive
              disabled={pending}
              onPress={() => {
                change(undefined);
              }}
            />
          </Section>
        </>
      ) : null}
    </>
  );
}

import { settle, type Schemas } from "@piqueld/client";
import { router, Stack } from "expo-router";
import { useState } from "react";

import { deploymentLink, Read, Unavailable, useItem } from "@/browse.tsx";
import { useChange } from "@/change.ts";
import { permitted } from "@/commands.ts";
import { Menu } from "@/filters.tsx";
import { HeaderItems } from "@/header.tsx";
import { Input } from "@/integration.tsx";
import { ProfileScreen, type ViewProfile } from "@/profileScreen.tsx";
import { failure } from "@/session.ts";
import { dateTime, since } from "@/time.ts";
import { toast } from "@/toast.tsx";
import { Button, Empty, Headline, Row, Section, size } from "@/ui.tsx";

type Volume = Schemas["VolumeView"];
const placeholder = "Choose an environment";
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

const filters = { All: undefined, Attached: "attached", Detached: "detached" } as const;
type Filter = keyof typeof filters;

function Content({ profile }: { profile: ViewProfile }) {
  const { item, open } = useItem();
  const [filter, select] = useState<Filter>("All");
  const [query, search] = useState("");
  const state = filters[filter];
  const term = query.trim().toLowerCase();
  return (
    <>
      {item !== undefined ? null : (
        <>
          <Stack.SearchBar
            placeholder="Find a volume"
            placement="integratedButton"
            autoCapitalize="none"
            onChangeText={({ nativeEvent }) => {
              search(nativeEvent.text);
            }}
          />
          <HeaderItems
            items={[
              {
                title: "Filter volumes",
                icon:
                  filter === "All"
                    ? "line.3.horizontal.decrease"
                    : "line.3.horizontal.decrease.circle.fill",
                items: (Object.keys(filters) as Filter[]).map((title) => ({
                  title,
                  on: title === filter,
                  run: () => {
                    select(title);
                  },
                })),
              },
            ]}
          />
        </>
      )}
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
          if (item !== undefined) {
            const volume = items.find(({ id }) => id === item);
            return volume === undefined ? (
              <Unavailable />
            ) : (
              <Detail volume={volume} profile={profile} />
            );
          }
          const rows = items
            .filter(
              (volume) =>
                (state === undefined || volume.state === state) &&
                [source(volume), volume.id, volume.docker_name]
                  .join(" ")
                  .toLowerCase()
                  .includes(term),
            )
            .sort((a, b) => (b.size_bytes ?? 0) - (a.size_bytes ?? 0));
          const total = rows.reduce((sum, { size_bytes }) => sum + (size_bytes ?? 0), 0);
          return rows.length === 0 ? (
            <Empty
              icon="externaldrive"
              title={items.length === 0 ? "No volumes" : "No matching volumes"}
            />
          ) : (
            <Section footer={`${size(total)} in total. Detached volumes keep their data.`}>
              {rows.map((volume) => (
                <Row
                  key={volume.id}
                  title={source(volume)}
                  {...(volume.state === "detached" ? { detail: "Detached" } : {})}
                  value={typeof volume.size_bytes === "number" ? size(volume.size_bytes) : "–"}
                  onPress={() => {
                    open(volume.id);
                  }}
                />
              ))}
            </Section>
          );
        }}
      </Read>
    </>
  );
}

/** One volume, and what can be done with it once nothing uses it. */
function Detail({ volume, profile }: { volume: Volume; profile: ViewProfile }) {
  const { confirm, sample, pending } = useChange(profile);
  const [choice, choose] = useState<string>(placeholder);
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
  const binding = volume.binding ?? undefined;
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
      `${verb} ${source(volume)}?`,
      description,
      verb,
      destination === undefined,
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
        if (destination === undefined) router.back();
        toast(
          destination === undefined
            ? `Deleted ${source(volume)}`
            : `Attached to ${destination.label}. Deploy it to use the data.`,
        );
      },
    );
  }
  return (
    <>
      <Stack.Screen options={{ title: "Volume" }} />
      <Headline
        title={source(volume)}
        tone={volume.state === "detached" ? "warn" : "ok"}
        detail={
          volume.state === "detached"
            ? "Nothing uses this volume. Its data stays until you delete it."
            : "In use by an environment."
        }
      />
      <Section>
        {typeof volume.size_bytes === "number" ? (
          <Row
            title="Size"
            value={size(volume.size_bytes)}
            {...(typeof volume.measured_at_ms === "number"
              ? { detail: `Measured ${since(volume.measured_at_ms)}` }
              : {})}
          />
        ) : null}
        <Row title="Created" value={dateTime(volume.created_at_ms)} />
        <Row title="Docker volume" code detail={volume.docker_name} />
        <Row title="ID" code detail={volume.id} />
        {visible && binding !== undefined ? (
          <Row
            title="Open environment"
            icon="square.stack.3d.up"
            {...deploymentLink(profile.id, binding.application_id, binding.environment_id)}
          />
        ) : null}
      </Section>
      {volume.state === "detached" &&
      (sample || permitted(profile, undefined, "system:operate")) ? (
        <>
          {targets.length > 0 ? (
            <Section
              title="Attach to an environment"
              footer="Use the name of a volume its manifest declares, and that isn’t attached yet."
            >
              <Menu
                label="Environment"
                value={choice}
                onChange={choose}
                choices={[placeholder, ...targets.map((row) => row.label)]}
              />
              <Input label="Volume name" value={input} onChangeText={type} />
              <Button
                title="Attach"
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

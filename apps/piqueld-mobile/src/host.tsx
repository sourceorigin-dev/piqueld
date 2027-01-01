import { settle, type Schemas } from "@piqueld/client";
import { Stack } from "expo-router";
import { useState } from "react";

import { Read } from "./browse.tsx";
import { readResult, SystemStatus, type Connection } from "./integration.tsx";
import { Empty, Row, Section, size } from "./ui.tsx";

/** What previews and images use of the host, and the limits on them. */
export function Capacity({ profile }: Connection) {
  return (
    <SystemStatus profile={profile} label="capacity">
      {({ previews, images, snapshots }) => (
        <>
          {previews !== undefined && previews !== null ? (
            <Section
              title="Previews"
              footer="CPU and memory count replicas that have both limits set."
            >
              <Row
                title="Running"
                value={`${String(previews.total)} of ${String(previews.limits.max_total)}`}
              />
              <Row title="CPU limits" value={`${String(previews.cpu_millis)} mCPU`} />
              <Row title="Memory limits" value={size(previews.memory_bytes)} />
              {previews.applications.map((app) => (
                <Row
                  key={app.id}
                  title={app.name}
                  value={`${String(app.previews)} of ${String(previews.limits.max_per_application)}`}
                />
              ))}
            </Section>
          ) : null}
          {images !== undefined ? (
            <Section title="Images">
              <Row title="Stored" value={String(images.images)} />
              <Row title="Removed since startup" value={size(images.reclaimed_bytes)} />
            </Section>
          ) : null}
          {snapshots !== undefined && snapshots !== null ? (
            <Section title="Largest local preview">
              <Row title="Files" value={snapshots.max_files.toLocaleString()} />
              <Row title="Upload" value={size(snapshots.max_upload_bytes)} />
              <Row title="Unpacked" value={size(snapshots.max_tree_bytes)} />
            </Section>
          ) : null}
        </>
      )}
    </SystemStatus>
  );
}

/** The settings in the daemon’s configuration file, to search and read. */
export function HostConfiguration({ profile }: Connection) {
  const [query, search] = useState("");
  const term = query.trim().toLowerCase();
  return (
    <>
      <Stack.SearchBar
        placeholder="Find a host setting"
        placement="integratedButton"
        autoCapitalize="none"
        onChangeText={({ nativeEvent }) => {
          search(nativeEvent.text);
        }}
      />
      <Read<Schemas["HostConfiguration"]>
        profile={profile}
        resource="host-configuration"
        label="host configuration"
        sample={() => ({
          groups: {
            Daemon: { listener: "127.0.0.1:8080", directory: "/var/lib/piqueld" },
            Docker: { socket: "/run/docker.sock" },
          },
        })}
        load={(client, signal) =>
          readResult(settle(client.GET("/api/v1/system/configuration", { signal })))
        }
      >
        {({ groups }) => {
          const sections = Object.entries(groups).flatMap(([group, entries]) => {
            const rows = Object.entries(entries).filter((entry) =>
              [group, ...entry].join(" ").toLowerCase().includes(term),
            );
            return rows.length === 0
              ? []
              : [
                  <Section key={group} title={group}>
                    {rows.map(([key, value]) => (
                      <Row key={key} title={key} code detail={value} />
                    ))}
                  </Section>,
                ];
          });
          return sections.length === 0 ? (
            <Empty icon="magnifyingglass" title="No matching host settings" />
          ) : (
            sections
          );
        }}
      </Read>
    </>
  );
}

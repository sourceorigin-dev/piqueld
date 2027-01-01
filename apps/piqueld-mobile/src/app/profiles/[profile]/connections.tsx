import { Sources } from "../../../sources.tsx";
import { settle, type Schemas } from "@piqueld/client";
import { useState } from "react";
import { Alert } from "react-native";

import { Read } from "../../../browse.tsx";
import { useChange } from "../../../change.ts";
import { permitted } from "../../../commands.ts";
import { DashboardLinks } from "../../../dashboard.tsx";
import { Search, Filters } from "../../../filters.tsx";
import { ProfileScreen, type ViewProfile } from "../../../profileScreen.tsx";
import { failure } from "../../../session.ts";
import { Button, Row, Section, size } from "../../../ui.tsx";

const tabs = ["Network", "Sources", "Capacity", "Host"] as const;
const example: Schemas["SystemStatus"] = {
  api_version: "v1",
  daemon_version: "0.9.0",
  instance_id: "sample",
  status: "ready",
  tailscale: {
    enabled: true,
    healthy: true,
    public_url_matches: true,
    state: "Connected",
    message: "Private dashboard available",
    dns_name: "console.example.ts.net",
  },
  dns: {
    providers: [
      { healthy: true, kind: "Cloudflare", message: "Zone verified", zones: ["example.com"] },
    ],
    certificates: [
      { name: "public", hostnames: ["*.example.com"], expires_at_ms: Date.now() + 6048000000 },
    ],
  },
  previews: {
    total: 3,
    cpu_millis: 1250,
    memory_bytes: 2147483648,
    applications: [{ id: "app-billing", name: "billing", previews: 3 }],
    limits: {
      max_per_application: 5,
      max_replicas: 2,
      max_total: 20,
      default_cpu_millis: 250,
      default_memory_bytes: 268435456,
    },
  },
  images: { images: 24, reclaimed_bytes: 104857600 },
};

export default function Connections() {
  return <ProfileScreen content={Content} />;
}
function Content({ profile }: { profile: ViewProfile }) {
  const [tab, set] = useState<(typeof tabs)[number]>("Network");
  const [query, search] = useState("");
  const { sample, pending, confirm } = useChange(profile);
  const system = sample || permitted(profile, undefined, "system:read");
  const operate = sample || permitted(profile, undefined, "system:operate");
  function check() {
    confirm(
      "Check DNS providers?",
      "Refresh provider health for this installation.",
      "Check",
      false,
      async (client, current, _, signal) => {
        if (!permitted(current, undefined, "system:operate"))
          throw new Error("You need system:operate.");
        const result = await settle(client.POST("/api/v1/system/dns/refresh", { signal }));
        if (!result.ok) throw failure(result.failure);
        return result.data.data.providers;
      },
      (providers) => {
        Alert.alert(
          "DNS checks complete",
          providers.map((item) => [item.name ?? item.kind, item.message].join(" • ")).join("\n"),
        );
      },
    );
  }
  return (
    <>
      <Filters choices={system ? tabs : tabs.slice(0, 2)} value={tab} onChange={set} />
      {tab === "Network" ? (
        <Read<Schemas["Addresses"]>
          profile={profile}
          label="addresses"
          resource="addresses"
          sensitive
          sample={() => ({
            public_url: "https://console.example.com",
            public_url_source: "configured",
            public_traffic: "direct",
            mcp_hostname_source: "changed",
            mcp_hostname: "mcp.example.com",
            webhook_hostname: "git.example.com",
          })}
          load={async (client, signal) => {
            const result = await settle(client.GET("/api/v1/system/addresses", { signal }));
            if (!result.ok) throw failure(result.failure);
            return result.data.data;
          }}
        >
          {(data) => (
            <Section title="Addresses">
              <Row
                title="Dashboard"
                icon="globe"
                detail={data.public_url}
                value={data.public_traffic ?? "Unknown"}
              />
              <Row title="MCP" detail={data.mcp_hostname ?? "No public hostname"} />
              <Row title="GitHub pushes" detail={data.webhook_hostname ?? "No webhook hostname"} />
            </Section>
          )}
        </Read>
      ) : null}
      {tab === "Sources" ? (
        <Sources profile={profile} />
      ) : tab === "Host" && system ? (
        <>
          <Search label="Find a host setting" value={query} onChange={search} />
          <Read<Schemas["HostConfiguration"]>
            profile={profile}
            sensitive
            resource="host-configuration"
            label="host configuration"
            sample={() => ({
              groups: {
                Daemon: { listener: "127.0.0.1:8080", directory: "/var/lib/piqueld" },
                Docker: { socket: "/run/docker.sock" },
              },
            })}
            load={async (client, signal) => {
              const result = await settle(client.GET("/api/v1/system/configuration", { signal }));
              if (!result.ok) throw failure(result.failure);
              return result.data.data;
            }}
          >
            {({ groups }) => {
              const sections = Object.entries(groups).flatMap(([group, entries]) => {
                const rows = Object.entries(entries).filter(([key, value]) =>
                  [group, key, value].join(" ").toLowerCase().includes(query.trim().toLowerCase()),
                );
                return rows.length === 0
                  ? []
                  : [
                      <Section key={group} title={group}>
                        {rows.map(([key, value]) => (
                          <Row key={key} title={key} detail={value} />
                        ))}
                      </Section>,
                    ];
              });
              return sections.length === 0 ? (
                <Section>
                  <Row title="No matching host settings" />
                </Section>
              ) : (
                sections
              );
            }}
          </Read>
        </>
      ) : system ? (
        <Read<Schemas["SystemStatus"]>
          profile={profile}
          sensitive
          resource="connections/status"
          label="system status"
          sample={() => example}
          load={async (client, signal) => {
            const result = await settle(client.GET("/api/v1/system/status", { signal }));
            if (!result.ok) throw failure(result.failure);
            return result.data.data;
          }}
        >
          {({ dns, tailscale, previews, images, snapshots, telemetry }) =>
            tab === "Network" ? (
              <>
                {tailscale !== undefined ? (
                  <Section title="Tailnet">
                    <Row
                      title={tailscale.dns_name ?? "Tailscale"}
                      value={tailscale.state}
                      detail={tailscale.message}
                      tone={!tailscale.enabled ? "muted" : tailscale.healthy ? "ok" : "bad"}
                    />
                  </Section>
                ) : null}
                {dns !== undefined ? (
                  <Section title="DNS and certificates">
                    {dns.providers.length === 0 ? <Row title="No DNS providers" /> : null}
                    {dns.providers.map((row, index) => (
                      <Row
                        key={index}
                        title={row.name ?? row.kind}
                        value={row.healthy ? "Healthy" : "Check failed"}
                        tone={row.healthy ? "ok" : "bad"}
                        detail={[row.zones.join(", "), row.message].filter(Boolean).join("\n")}
                      />
                    ))}
                    {dns.certificates.map((row) => (
                      <Row
                        key={row.name}
                        title={row.hostnames.join(", ")}
                        detail={
                          row.error ??
                          (typeof row.expires_at_ms === "number"
                            ? "Expires " + new Date(row.expires_at_ms).toLocaleString()
                            : "No expiry reported")
                        }
                        tone={typeof row.error === "string" ? "bad" : "muted"}
                      />
                    ))}
                    {operate && dns.providers.length > 0 ? (
                      <Button title="Check DNS providers" disabled={pending} onPress={check} />
                    ) : null}
                  </Section>
                ) : null}
                {telemetry !== undefined && telemetry.destinations.length > 0 ? (
                  <Section title="Telemetry">
                    {telemetry.destinations.map((row, index) => (
                      <Row
                        key={index}
                        title={row.endpoint}
                        value={
                          row.failing ? "Failing" : row.connected === true ? "Connected" : "Idle"
                        }
                        tone={row.failing ? "bad" : "muted"}
                        detail={`${String(row.dropped)} dropped`}
                      />
                    ))}
                  </Section>
                ) : null}
              </>
            ) : (
              <>
                {previews !== undefined && previews !== null ? (
                  <Section
                    title="Previews"
                    footer="Limits include replicas with both CPU and memory limits."
                  >
                    <Row
                      title="Total"
                      value={`${String(previews.total)} / ${String(previews.limits.max_total)}`}
                    />
                    <Row title="CPU limits" value={`${String(previews.cpu_millis)} mCPU`} />
                    <Row title="Memory limits" value={size(previews.memory_bytes)} />
                    {previews.applications.map((app) => (
                      <Row
                        key={app.id}
                        title={app.name}
                        value={`${String(app.previews)} / ${String(previews.limits.max_per_application)}`}
                      />
                    ))}
                  </Section>
                ) : null}
                {images !== undefined ? (
                  <Section title="Images">
                    <Row title="Images" value={String(images.images)} />
                    <Row title="Removed since startup" value={size(images.reclaimed_bytes)} />
                  </Section>
                ) : null}
                {snapshots !== undefined && snapshots !== null ? (
                  <Section title="Snapshot limits">
                    <Row title="Files" value={snapshots.max_files.toLocaleString()} />
                    <Row title="Upload" value={size(snapshots.max_upload_bytes)} />
                    <Row title="Unpacked" value={size(snapshots.max_tree_bytes)} />
                  </Section>
                ) : null}
              </>
            )
          }
        </Read>
      ) : null}
      <DashboardLinks
        profile={profile}
        links={{
          "Networking and ingress": "/dashboard/settings?tab=networking",
          "Configure connections": "/dashboard/settings?tab=connections",
          ...(system ? { "Host configuration": "/dashboard/settings?tab=host" } : {}),
        }}
      />
    </>
  );
}

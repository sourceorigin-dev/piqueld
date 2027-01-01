import { settle, type Schemas } from "@piqueld/client";
import { useState, type ReactNode } from "react";

import { Read } from "../../../browse.tsx";
import { ProfileScreen, useProfileVisible, type ViewProfile } from "../../../profileScreen.tsx";
import type { Profile } from "../../../profiles.ts";
import { sampleStats, sampleChecks } from "../../../sample.ts";
import { envelope, failure } from "../../../session.ts";
import { Button, Row, Section, Screen, clock, size } from "../../../ui.tsx";

export default function Daemon() {
  return <ProfileScreen content={Content} live={Live} />;
}

function Live({ profile, children }: { profile: Profile; children: ReactNode }) {
  return (
    <Screen>
      {children}
      <Content profile={profile} />
    </Screen>
  );
}

interface Props {
  profile: Profile | ViewProfile;
}

function Content({ profile }: Props) {
  const visible = useProfileVisible();
  return (
    <>
      <Read
        profile={profile}
        resource="system/status"
        label="version"
        sample={() => ({ daemon_version: "0.9.0", api_version: "v1" })}
        load={async (client, signal) => {
          const result = await settle(client.GET("/api/v1/system/status", { signal }));
          if (!result.ok) throw failure(result.failure);
          const data = envelope(result.data);
          if (typeof data?.daemon_version !== "string") throw new Error("Missing daemon version.");
          return { daemon_version: data.daemon_version, api_version: data.api_version };
        }}
      >
        {(status) => (
          <Section>
            <Row
              title={`piqueld ${status.daemon_version}`}
              icon="server.rack"
              value={`API ${status.api_version}`}
            />
          </Section>
        )}
      </Read>
      {visible ? <Checks profile={profile} /> : null}
      <Read
        profile={profile}
        resource="system/resources"
        label="resource usage"
        sensitive
        interval={() => 30000}
        sample={() => sampleStats}
        load={async (client, signal) => {
          const result = await settle(client.GET("/api/v1/system/resources", { signal }));
          if (!result.ok) throw failure(result.failure);
          const data = envelope(result.data);
          if (typeof data?.sampled_at_ms !== "number") throw new Error("Missing resource sample.");
          return data;
        }}
      >
        {(stats) => <Resources stats={stats} />}
      </Read>
    </>
  );
}

function Resources({ stats: s }: { stats: Schemas["DaemonStats"] }) {
  const days = Math.floor(s.uptime_seconds / 86400);
  const hours = Math.floor(s.uptime_seconds / 3600) % 24;
  const minutes = Math.floor(s.uptime_seconds / 60) % 60;
  return (
    <>
      <Section title={`Process at ${clock(s.sampled_at_ms)}`}>
        <Row title="Uptime" value={`${String(days)}d ${String(hours)}h ${String(minutes)}m`} />
        <Row
          title="CPU"
          value={typeof s.cpu_percent === "number" ? `${s.cpu_percent.toFixed(1)}%` : "Unavailable"}
        />
        <Row
          title="Memory"
          value={typeof s.memory_bytes === "number" ? size(s.memory_bytes) : "Unavailable"}
        />
      </Section>
      <Section title="Operations">
        <Row title="Running" value={String(s.running_operations)} />
        <Row
          title="Queued"
          value={String(s.queued_operations)}
          {...(typeof s.oldest_queued_operation_ms === "number"
            ? {
                detail: `Longest wait ${(s.oldest_queued_operation_ms / 1000).toFixed(0)}s`,
              }
            : {})}
        />
      </Section>
      <Section title="Storage">
        <Row
          title="Free disk space"
          value={
            typeof s.available_disk_bytes === "number"
              ? size(s.available_disk_bytes)
              : "Unavailable"
          }
        />
        <Row title="Database" value={size(s.database_bytes)} />
        <Row title="Write-ahead log" value={size(s.wal_bytes)} />
        <Row title="Build output" value={size(s.build_output_bytes)} />
        <Row title="Events" value={s.events.toLocaleString()} />
        <Row title="Diagnostics" value={s.diagnostics.toLocaleString()} />
      </Section>
    </>
  );
}

const results = {
  pass: { tone: "ok", value: "Passed" },
  warn: { tone: "warn", value: "Warning" },
  fail: { tone: "bad", value: "Failed" },
  skip: { tone: "muted", value: "Skipped" },
} as const;

function Checks({ profile }: Props) {
  const [run, setRun] = useState(0);
  return (
    <>
      <Section
        {...(profile.origin === undefined
          ? {}
          : {
              footer:
                "Requires system:read. The daemon may contact its public URL, GitHub and the MCP endpoint.",
            })}
      >
        <Button
          title={run === 0 ? "Run checks" : "Run checks again"}
          onPress={() => {
            setRun(run + 1);
          }}
        />
      </Section>
      {run === 0 ? null : (
        <Read
          key={run}
          profile={profile}
          resource="system/checks"
          label="installation checks"
          sensitive
          sample={() => sampleChecks}
          load={async (client, signal) => {
            const result = await settle(client.GET("/api/v1/system/checks", { signal }));
            if (!result.ok) throw failure(result.failure);
            const data = envelope(result.data);
            if (!Array.isArray(data?.checks)) throw new Error("Missing installation checks.");
            return [...data.checks, ...(data.features ?? [])];
          }}
        >
          {(rows) => (
            <Section title="Installation checks" plain>
              {rows.map(({ id, status, message, next_step }, i) => (
                <Row
                  key={`${id}-${String(i)}`}
                  title={id.replaceAll("_", " ").toUpperCase()}
                  detail={[message, next_step].filter(Boolean).join("\n")}
                  {...results[status]}
                />
              ))}
            </Section>
          )}
        </Read>
      )}
    </>
  );
}

/** A profile’s deployment checks, ingress and findings for visible applications. */
import type { ReadinessStatus, Schemas } from "@piqueld/client";
import { useQuery } from "@tanstack/react-query";
import { Stack, router } from "expo-router";
import { useState, type ReactNode } from "react";
import { RefreshControl } from "react-native";

import { Read, ActivityLink, deploymentLink } from "../../../browse.tsx";
import { running } from "../../../deploymentStatus.ts";
import { deploymentId } from "../../../deployments.ts";
import { polling, unavailable } from "../../../health.ts";
import {
  changeProfile,
  ProfileScreen,
  profiles,
  useProfileVisible,
} from "../../../profileScreen.tsx";
import type { Profile } from "../../../profiles.ts";
import { sample } from "../../../sample.ts";
import { PermissionDenied, responseObject, listApplications, failure } from "../../../session.ts";
import { operationLabel, problemStatus } from "../../../status.ts";
import { Button, Entry, Headline, Row, Screen, Section } from "../../../ui.tsx";

export default function Overview() {
  return <ProfileScreen content={Sample} live={Live} />;
}

function Sample() {
  return (
    <>
      <Stack.Screen options={{ title: sample.name }} />
      <Headline title="Ready to deploy" detail="Sample data. No live checks." tone="ok" />
      <ApplicationLink id={sample.id} overview={sample.overview} />
      <Applications id={sample.id} overview={sample.overview} />
      <Checks
        id={sample.id}
        http={<Row title="HTTP" value="Live" tone="ok" />}
        status={{
          ready: true,
          database: { status: "ready" },
          docker: { status: "ready" },
          swarm: { status: "ready" },
          ingress: { enabled: true, healthy: true, message: "", routes: [] },
        }}
      />
    </>
  );
}

function observed(ms: number): string {
  return new Date(ms).toLocaleString([], { dateStyle: "short", timeStyle: "medium" });
}

function errorTone(error: Error) {
  return error instanceof PermissionDenied ? "muted" : "warn";
}

function Live({ profile, children }: { profile: Profile; children: ReactNode }) {
  const visible = useProfileVisible();
  const http = useQuery(
    { ...profiles.liveness(profile), ...polling, subscribed: visible },
    profiles.queries,
  );
  const health = useQuery(
    { ...profiles.health(profile), ...polling, subscribed: visible },
    profiles.queries,
  );
  const [pulling, setPulling] = useState(false);
  const refresh = () => {
    if (!visible || pulling) return;
    setPulling(true);
    void profiles.queries
      .refetchQueries({ queryKey: [profile.id], type: "active" }, { cancelRefetch: false })
      .finally(() => {
        setPulling(false);
      });
  };
  const snapshot = health.isError || health.isStale ? undefined : health.data;
  const status = snapshot?.dependencies.data;
  const last = health.dataUpdatedAt === 0 ? "" : `Last checked ${observed(health.dataUpdatedAt)}`;
  return (
    <Screen refreshControl={<RefreshControl refreshing={pulling} onRefresh={refresh} />}>
      <Stack.Screen options={{ title: profile.name }} />
      {children}
      {health.isPending ? (
        <Section>
          <Row title="Checking deployment readiness" busy />
        </Section>
      ) : health.isError ? (
        <Headline
          title={unavailable(health.error)}
          detail={[health.error.message, last].filter(Boolean).join("\n")}
          tone={errorTone(health.error)}
        />
      ) : snapshot === undefined ? (
        <Headline title="Checks are stale" detail={last} tone="warn" />
      ) : status === undefined ? (
        <Headline
          title={`Readiness: ${unavailable(snapshot.dependencies.error)}`}
          detail={`${snapshot.dependencies.error.message}\n${last}`}
          tone={errorTone(snapshot.dependencies.error)}
        />
      ) : (
        <Headline
          title={status.ready ? "Ready to deploy" : "Not ready to deploy"}
          detail={last}
          tone={status.ready ? "ok" : "bad"}
        />
      )}
      <ApplicationLink id={profile.id} overview={snapshot?.applications.data} />
      {snapshot?.applications.data === undefined ? null : <Pinned profile={profile} />}
      {snapshot === undefined ? null : snapshot.applications.error === undefined ? (
        <Applications id={profile.id} overview={snapshot.applications.data} />
      ) : (
        <Section footer={snapshot.applications.error.message}>
          <Row
            title="Applications"
            value={unavailable(snapshot.applications.error)}
            tone={errorTone(snapshot.applications.error)}
          />
        </Section>
      )}
      <Checks
        id={profile.id}
        status={status}
        http={
          http.isPending ? (
            <Row title="HTTP" busy />
          ) : http.isError ? (
            <Row title="HTTP" value="Unreachable" tone="warn" />
          ) : http.isStale ? (
            <Row title="HTTP" value="Stale" tone="warn" />
          ) : (
            <Row
              title="HTTP"
              value={http.data ? "Live" : "Unexpected reply"}
              tone={http.data ? "ok" : "warn"}
            />
          )
        }
      />
      <Section>
        <Button
          title={pulling ? "Refreshing…" : "Refresh now"}
          onPress={refresh}
          disabled={pulling}
        />
      </Section>
    </Screen>
  );
}

function Pinned({ profile }: { profile: Profile }) {
  const pins = profile.pins;
  if (pins === undefined || pins.length === 0) return null;
  return (
    <Read<Schemas["ApplicationSummary"][]>
      profile={profile}
      sensitive
      resource="pins"
      label="pinned environments"
      interval={() => 30000}
      sample={() => []}
      load={async (client, signal) => {
        const result = await listApplications(client, signal);
        if (!result.ok) throw failure(result.failure);
        return result.data;
      }}
    >
      {(apps) => (
        <Section title="Pinned" plain>
          {pins.map((id) => {
            const app = apps.find((item) => item.environments.some((env) => env.id === id));
            const environment = app?.environments.find(
              (item) => item.id === id && item.application_id === app.id,
            );
            if (app === undefined || environment === undefined)
              return (
                <Button
                  key={id}
                  title="Remove unavailable pin"
                  onPress={() => {
                    changeProfile(() => {
                      profiles.togglePin(profile, id);
                    });
                  }}
                />
              );
            const status = running(environment);
            return (
              <Row
                key={id}
                title={`${app.name} / ${environment.name}`}
                icon="pin.fill"
                value={status.label}
                tone={status.tone}
                {...deploymentLink(profile.id, app.id, id)}
              />
            );
          })}
        </Section>
      )}
    </Read>
  );
}

interface OverviewProps {
  id: string;
  overview: Schemas["Overview"] | undefined;
}

function ApplicationLink({ id, overview }: OverviewProps) {
  const count = overview?.problem_count ?? 0;
  return (
    <Section>
      {overview === undefined ? null : (
        <Row
          title="Applications"
          icon="square.grid.2x2"
          value={String(overview.applications)}
          detail={
            count === 0
              ? "No problems reported"
              : `${String(count)} ${count === 1 ? "problem needs" : "problems need"} attention`
          }
          hint="Lists the applications"
          onPress={() => {
            router.push({
              pathname: "/profiles/[profile]/applications",
              params: { profile: id },
            });
          }}
        />
      )}
      <ActivityLink id={id} />
      <Row
        title="Administration"
        icon="gearshape"
        onPress={() => {
          router.push({ pathname: "/profiles/[profile]/admin", params: { profile: id } });
        }}
      />
    </Section>
  );
}

function Checks({
  id,
  http,
  status,
}: {
  id: string;
  http: ReactNode;
  status: ReadinessStatus | undefined;
}) {
  const ingress = responseObject(status?.ingress);
  return (
    <>
      <Section title="Instance">
        <Row
          title="Daemon"
          icon="server.rack"
          hint="Shows resources and installation checks"
          onPress={() => {
            router.push({ pathname: "/profiles/[profile]/daemon", params: { profile: id } });
          }}
        />
        {http}
        {status === undefined
          ? null
          : (["database", "docker", "swarm"] as const).map((key) => {
              const check = status[key];
              const title = { database: "Database", docker: "Docker", swarm: "Swarm" }[key];
              return check.status === "ready" ? (
                <Row key={key} title={title} value="Ready" tone="ok" />
              ) : (
                <Row key={key} title={title} value="Failed" tone="bad" detail={check.message} />
              );
            })}
      </Section>
      {ingress === undefined ? null : (
        <Section title="Ingress">
          <IngressRow title="HTTPS ingress" check={ingress} />
          {ingress.private?.enabled === true ? (
            <IngressRow title="Private traffic" check={ingress.private} />
          ) : null}
        </Section>
      )}
    </>
  );
}

function IngressRow({
  title,
  check,
}: {
  title: string;
  check: Pick<Schemas["IngressStatus"], "enabled" | "healthy" | "message">;
}) {
  if (!check.enabled && (check.healthy || check.message === ""))
    return <Row title={title} value="Off" />;
  if (check.healthy) return <Row title={title} value="Healthy" tone="ok" />;
  return (
    <Row
      title={title}
      value="Unhealthy"
      tone="warn"
      {...(check.message === "" ? {} : { detail: check.message })}
    />
  );
}

function Applications({ id, overview }: OverviewProps) {
  if (overview === undefined) {
    return (
      <Headline
        title="No application access"
        detail="Ask an administrator for apps:read access to view applications."
        tone="muted"
      />
    );
  }
  const healthy = overview.healthy_replicas ?? undefined;
  const desired = overview.desired_replicas ?? undefined;
  const count = overview.problem_count;
  const newest = overview.newest_observation_ms ?? undefined;
  const incomplete = overview.missing_observations > 0 || overview.stale_observations > 0;
  return (
    <>
      {count === 0 ? null : (
        <Section
          plain
          title="Needs attention"
          {...(count > overview.problems.length
            ? {
                footer: `Showing ${String(overview.problems.length)} of ${String(count)} findings.`,
              }
            : {})}
        >
          {overview.problems.map((problem) => (
            <Entry
              key={`${problem.environment_id}-${problem.kind}-${problem.operation_id ?? ""}`}
              subject={`${problem.application} / ${problem.environment}`}
              time={problem.observed_at_ms}
              {...deploymentLink(
                id,
                problem.application_id,
                problem.environment_id,
                deploymentId(problem),
              )}
              detail={problem.reason}
              title={problemStatus[problem.kind].label}
              tone={problemStatus[problem.kind].tone}
            />
          ))}
        </Section>
      )}
      {overview.active.length === 0 ? null : (
        <Section plain title="In progress">
          {overview.active.map((change) => (
            <Entry
              key={change.operation_id}
              time={change.updated_at_ms}
              subject={`${change.application} / ${change.environment}`}
              {...deploymentLink(
                id,
                change.application_id,
                change.environment_id,
                deploymentId(change),
              )}
              title={`${operationLabel[change.kind]} revision ${String(change.target_generation)}`}
              tone="pending"
            />
          ))}
        </Section>
      )}
      <Section title="Installation" footer={`Snapshot ${observed(overview.as_of_ms)}`}>
        <Row title="Environments" value={String(overview.environments)} />
        <Row title="Previews" value={String(overview.previews)} />
        {healthy === undefined || desired === undefined ? null : (
          <Row
            title="Healthy replicas"
            value={`${String(healthy)} of ${String(desired)}`}
            tone={healthy < desired ? "warn" : "ok"}
          />
        )}
        {incomplete ? (
          <Row
            title="Replica observations"
            value="Incomplete"
            tone="warn"
            detail={`${String(overview.stale_observations)} stale, ${String(overview.missing_observations)} missing. Only fresh observations count toward totals.`}
          />
        ) : null}
        {newest === undefined ? null : <Row title="Last observation" detail={observed(newest)} />}
      </Section>
    </>
  );
}

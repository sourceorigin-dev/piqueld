/** A profile’s deployment checks, ingress and findings for visible applications. */
import type { ReadinessStatus, Schemas } from "@piqueld/client";
import { useQuery } from "@tanstack/react-query";
import { Stack, router, useIsFocused } from "expo-router";
import { useState, useSyncExternalStore, type ReactNode } from "react";
import { AppState, RefreshControl } from "react-native";

import { polling, unavailable } from "../../../health.ts";
import { ProfileScreen, profiles, type ViewProfile } from "../../../profileScreen.tsx";
import type { Profile } from "../../../profiles.ts";
import { operationLabel, problemStatus } from "../../../status.ts";
import { Button, Headline, Row, Screen, Section } from "../../../ui.tsx";

export default function Overview() {
  return <ProfileScreen content={Sample} live={Live} />;
}

function Sample({ profile }: { profile: ViewProfile }) {
  return (
    <>
      <Stack.Screen options={{ title: profile.name }} />
      <Headline title="Ready to deploy" detail="Sample data. No live checks." tone="ok" />
      <ApplicationLink id={profile.id} overview={profile.overview} />
      <Checks
        http={<Row title="HTTP" value="Live" tone="ok" />}
        status={{
          ready: true,
          database: { status: "ready" },
          docker: { status: "ready" },
          swarm: { status: "ready" },
          ingress: { enabled: true, healthy: true, message: "", routes: [] },
        }}
      />
      <Applications overview={profile.overview} />
    </>
  );
}

function subscribe(listener: () => void) {
  const subscription = AppState.addEventListener("change", listener);
  return () => {
    subscription.remove();
  };
}

function observed(ms: number): string {
  return new Date(ms).toLocaleString([], { dateStyle: "short", timeStyle: "medium" });
}

function Live({ profile, children }: { profile: Profile; children: ReactNode }) {
  const active = useSyncExternalStore(subscribe, () => AppState.currentState === "active");
  const visible = useIsFocused() && active;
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
    const options = { cancelRefetch: false };
    void Promise.all([http.refetch(options), health.refetch(options)]).finally(() => {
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
          tone="warn"
        />
      ) : snapshot === undefined ? (
        <Headline title="Checks are stale" detail={last} tone="warn" />
      ) : status === undefined ? (
        <Headline
          title={`Readiness: ${snapshot.dependencies.error}`}
          detail={`${snapshot.dependencies.detail}\n${last}`}
          tone="muted"
        />
      ) : (
        <Headline
          title={status.ready ? "Ready to deploy" : "Not ready to deploy"}
          detail={last}
          tone={status.ready ? "ok" : "bad"}
        />
      )}
      <ApplicationLink id={profile.id} overview={snapshot?.applications.data} />
      <Checks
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
      {snapshot === undefined ? null : snapshot.applications.error === undefined ? (
        <Applications overview={snapshot.applications.data} />
      ) : (
        <Section footer={snapshot.applications.detail}>
          <Row title="Applications" value={snapshot.applications.error} />
        </Section>
      )}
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

function ApplicationLink({
  id,
  overview,
}: {
  id: string;
  overview: Schemas["Overview"] | undefined;
}) {
  if (overview === undefined) return null;
  const count = overview.problem_count;
  return (
    <Section>
      <Row
        title="Applications"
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
    </Section>
  );
}

function Checks({ http, status }: { http: ReactNode; status: ReadinessStatus | undefined }) {
  const ingress = status?.ingress;
  return (
    <>
      <Section title="Instance">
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
          {!ingress.healthy ? (
            <Row title="HTTPS ingress" value="Unhealthy" tone="warn" detail={ingress.message} />
          ) : ingress.enabled ? (
            <Row title="HTTPS ingress" value="Healthy" tone="ok" />
          ) : (
            <Row title="HTTPS ingress" value="Off" />
          )}
          {ingress.private?.enabled !== true ? null : ingress.private.healthy ? (
            <Row title="Private traffic" value="Healthy" tone="ok" />
          ) : (
            <Row
              title="Private traffic"
              value="Unhealthy"
              tone="warn"
              detail={ingress.private.message}
            />
          )}
        </Section>
      )}
    </>
  );
}

function Applications({ overview }: { overview: Schemas["Overview"] | undefined }) {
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
          title="Needs attention"
          {...(count > overview.problems.length
            ? {
                footer: `Showing ${String(overview.problems.length)} of ${String(count)} findings.`,
              }
            : {})}
        >
          {overview.problems.map((problem) => (
            <Row
              key={`${problem.environment_id}-${problem.kind}`}
              title={`${problem.application}, ${problem.environment}`}
              detail={`${problem.reason}\nObserved ${observed(problem.observed_at_ms)}`}
              value={problemStatus[problem.kind].label}
              tone={problemStatus[problem.kind].tone}
            />
          ))}
        </Section>
      )}
      {overview.active.length === 0 ? null : (
        <Section title="In progress">
          {overview.active.map((change) => (
            <Row
              key={change.operation_id}
              title={`${change.application}, ${change.environment}`}
              detail={`Generation ${String(change.target_generation)}`}
              value={operationLabel[change.kind]}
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

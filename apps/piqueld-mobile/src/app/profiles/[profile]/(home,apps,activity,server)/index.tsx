/** A profile’s deployment checks, ingress and findings for visible applications. */
import type { ReadinessStatus, Schemas } from "@piqueld/client";
import { Stack, router } from "expo-router";
import type { ReactNode } from "react";

import { deploymentLink } from "@/browse.tsx";
import { deploymentId } from "@/deployments.ts";
import { HeaderItems } from "@/header.tsx";
import { polling, unavailable } from "@/health.ts";
import {
  changeProfile,
  endProfile,
  profiles,
  ProfileScreen,
  renameProfile,
  useLive,
  useOpenProfile,
  useProfiles,
  type ViewProfile,
} from "@/profileScreen.tsx";
import type { Profile } from "@/profiles.ts";
import { sample } from "@/sample.ts";
import { PermissionDenied, responseObject } from "@/session.ts";
import { operationLabel, problemStatus } from "@/status.ts";
import { Headline, Row, Section } from "@/ui.tsx";

export default function Overview() {
  const { login } = useOpenProfile();
  return (
    <>
      <Stack.Screen options={{ title: login?.name ?? sample.name }} />
      <ProfileMenu />
      <ProfileScreen content={Content} />
    </>
  );
}

/** Switch to another profile, or change this one. */
function ProfileMenu() {
  const { login } = useOpenProfile();
  const others = (useProfiles() ?? []).filter(({ id }) => id !== login?.id);
  return (
    <HeaderItems
      placement="left"
      items={[
        {
          title: "Profiles",
          icon: "person.crop.circle",
          items: [
            {
              group: [
                ...others.map((profile) => ({
                  title: profile.name,
                  detail: profile.signedIn ? profile.account.username : "Signed out",
                  icon: "server.rack" as const,
                  run: () => {
                    changeProfile(() => {
                      profiles.select(profile);
                      router.replace({
                        pathname: "/profiles/[profile]",
                        params: { profile: profile.id },
                      });
                    });
                  },
                })),
                {
                  title: "Add profile",
                  icon: "plus",
                  run: () => {
                    router.push("/add-profile");
                  },
                },
                {
                  title: "All profiles",
                  icon: "list.bullet",
                  run: () => {
                    router.dismissTo("/profiles");
                  },
                },
              ],
            },
            login === undefined
              ? null
              : {
                  group: [
                    {
                      title: "Rename",
                      icon: "pencil",
                      detail: `${login.account.username} on ${new URL(login.origin).host}`,
                      run: () => {
                        renameProfile(login);
                      },
                    },
                    {
                      title: "Sign out",
                      icon: "rectangle.portrait.and.arrow.right",
                      run: () => {
                        endProfile(login, false);
                      },
                    },
                    {
                      title: "Remove profile",
                      icon: "trash",
                      destructive: true,
                      run: () => {
                        endProfile(login, true);
                      },
                    },
                  ],
                },
          ],
        },
      ]}
    />
  );
}

function Content({ profile }: { profile: ViewProfile }) {
  return profile.origin === undefined ? <Sample /> : <Live profile={profile} />;
}

function Sample() {
  return (
    <>
      <Headline title="Ready to deploy" detail="Sample data. No live checks." tone="ok" />
      <ApplicationLink id={sample.id} overview={sample.overview} />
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
      <Applications id={sample.id} overview={sample.overview} />
    </>
  );
}

function observed(ms: number): string {
  return new Date(ms).toLocaleString([], { dateStyle: "short", timeStyle: "medium" });
}

function errorTone(error: Error) {
  return error instanceof PermissionDenied ? "muted" : "warn";
}

function Live({ profile }: { profile: Profile }) {
  const http = useLive(profile, (login) => ({ ...profiles.liveness(login), ...polling }));
  const health = useLive(profile, (login) => ({ ...profiles.health(login), ...polling }));
  const snapshot = health.data;
  const status = snapshot?.dependencies.data;
  const last = health.dataUpdatedAt === 0 ? "" : `Last checked ${observed(health.dataUpdatedAt)}`;
  return (
    <>
      {snapshot === undefined ? (
        health.error === null ? (
          <Section>
            <Row title="Checking deployment readiness" busy />
          </Section>
        ) : (
          <Headline
            title={unavailable(health.error)}
            detail={health.error.message}
            tone={errorTone(health.error)}
          />
        )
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
      <Checks
        status={status}
        http={
          http.isPending ? (
            <Row title="HTTP" busy />
          ) : http.isError ? (
            <Row title="HTTP" value="Unreachable" tone="warn" />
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
    </>
  );
}

interface OverviewProps {
  id: string;
  overview: Schemas["Overview"] | undefined;
}

function ApplicationLink({ id, overview }: OverviewProps) {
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
  const ingress = responseObject(status?.ingress);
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
          title="Needs attention"
          {...(count > overview.problems.length
            ? {
                footer: `Showing ${String(overview.problems.length)} of ${String(count)} findings.`,
              }
            : {})}
        >
          {overview.problems.map((problem) => (
            <Row
              key={`${problem.environment_id}-${problem.kind}-${problem.operation_id ?? ""}`}
              title={`${problem.application}, ${problem.environment}`}
              {...deploymentLink(
                id,
                problem.application_id,
                problem.environment_id,
                deploymentId(problem),
              )}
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
              {...deploymentLink(
                id,
                change.application_id,
                change.environment_id,
                deploymentId(change),
              )}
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

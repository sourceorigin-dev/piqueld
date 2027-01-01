import type { Schemas } from "@piqueld/client";
import { router, Stack } from "expo-router";

import { deploymentLink } from "@/browse.tsx";
import { deploymentId } from "@/deployments.ts";
import { HeaderItems } from "@/header.tsx";
import {
  changeProfile,
  endProfile,
  profiles,
  ProfileScreen,
  renameProfile,
  useOpenProfile,
  useProfiles,
  type ViewProfile,
} from "@/profileScreen.tsx";
import { checks, failure, useHealth } from "@/readiness.tsx";
import { sample } from "@/sample.ts";
import { operationLabel, problemStatus } from "@/status.ts";
import { Empty, Entry, Headline, plural, Row, Section, type RowProps } from "@/ui.tsx";

export default function Home() {
  const { login } = useOpenProfile();
  useHealth(login ?? sample);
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
  const health = useHealth(profile);
  const overview = health.data?.applications.data;
  const denied = health.data?.applications.error;
  const rows = checks(health);
  if (health.data !== undefined && denied === undefined && overview === undefined)
    return (
      <>
        <Empty
          icon="eye.slash"
          title="No applications to show"
          detail="Ask an administrator for apps:read access to follow deployments here."
        />
        <Daemon rows={rows} />
      </>
    );
  return (
    <>
      <Summary overview={overview} />
      {denied === undefined ? null : (
        <Section>
          <Row title="Problems and rollouts" detail={denied.message} {...failure(denied)} />
        </Section>
      )}
      {overview === undefined ? null : <Findings profile={profile.id} overview={overview} />}
      <Daemon rows={rows} />
    </>
  );
}

/** What the whole installation is doing, in one sentence. */
function Summary({ overview }: { overview: Schemas["Overview"] | undefined }) {
  if (overview === undefined) return null;
  const { problem_count: problems, active } = overview;
  return problems > 0 ? (
    <Headline title={`${plural(problems, "problem")} found`} tone="bad" />
  ) : active.length > 0 ? (
    <Headline title={`Deploying ${plural(active.length, "environment")}`} tone="pending" />
  ) : (
    <Headline title="Nothing needs attention" tone="ok" />
  );
}

/** What needs someone, then what is changing now. */
function Findings({ profile, overview }: { profile: string; overview: Schemas["Overview"] }) {
  const { problems, problem_count: count, active } = overview;
  return (
    <>
      {problems.length === 0 ? null : (
        <Section
          title="Needs attention"
          {...(count > problems.length
            ? { footer: `Showing ${String(problems.length)} of ${String(count)} problems.` }
            : {})}
        >
          {problems.map((problem) => (
            <Entry
              key={`${problem.environment_id}-${problem.kind}-${problem.operation_id ?? ""}`}
              subject={`${problem.application} / ${problem.environment}`}
              time={problem.observed_at_ms}
              detail={problem.reason}
              title={problemStatus[problem.kind].label}
              tone={problemStatus[problem.kind].tone}
              {...deploymentLink(
                profile,
                problem.application_id,
                problem.environment_id,
                deploymentId(problem),
              )}
            />
          ))}
        </Section>
      )}
      {active.length === 0 ? null : (
        <Section title="In progress">
          {active.map((change) => (
            <Entry
              key={change.operation_id}
              time={change.updated_at_ms}
              subject={`${change.application} / ${change.environment}`}
              title={`${operationLabel[change.kind]} revision ${String(change.target_generation)}`}
              tone="pending"
              {...deploymentLink(
                profile,
                change.application_id,
                change.environment_id,
                deploymentId(change),
              )}
            />
          ))}
        </Section>
      )}
    </>
  );
}

/** One line while the daemon is fine, and each check that isn’t. */
function Daemon({ rows }: { rows: RowProps[] }) {
  const failing = rows.filter(({ tone }) => tone === "bad" || tone === "warn");
  const status: Partial<RowProps> =
    failing.length > 0
      ? { value: "Needs attention", tone: "warn" }
      : rows.some(({ tone }) => tone === "ok")
        ? { value: "Ready to deploy", tone: "ok" }
        : rows[0] === undefined
          ? { busy: true }
          : { value: rows[0].value ?? "Unavailable" };
  return (
    <Section>
      <Row title="Daemon" icon="server.rack" {...status} />
      {failing.map((row) => (
        <Row key={row.title} {...row} />
      ))}
    </Section>
  );
}

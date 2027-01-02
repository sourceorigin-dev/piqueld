import type { Schemas } from "@piqueld/client";
import { router, Stack } from "expo-router";
import { Alert } from "react-native";

import { AlertsProblem, openAlerts } from "@/alerts.tsx";
import { deploymentLink } from "@/browse.tsx";
import { deploymentId } from "@/deployments.ts";
import { running } from "@/deploymentStatus.ts";
import { useLeaveProfile } from "@/drafts.tsx";
import { Fleet } from "@/fleet.tsx";
import { HeaderItems } from "@/header.tsx";
import { checks, failure, summary, type Check } from "@/healthStatus.ts";
import {
  changeProfile,
  endProfile,
  profiles,
  ProfileScreen,
  renameProfile,
  togglePin,
  useOpenProfile,
  useProfiles,
  type ViewProfile,
} from "@/profileScreen.tsx";
import type { Profile } from "@/profiles.ts";
import { useHealth } from "@/readiness.tsx";
import { sample } from "@/sample.ts";
import { operationLabel, problemStatus } from "@/status.ts";
import { Button, Empty, Entry, Row, Section } from "@/ui.tsx";

export default function Home() {
  const { login, reset } = useOpenProfile();
  return (
    <>
      <Stack.Screen options={{ title: login?.name ?? sample.name }} />
      {login === undefined ? (
        <>
          <HeaderItems
            placement="left"
            items={[
              {
                title: "Exit sample",
                icon: "xmark",
                run: () => {
                  router.dismissTo("/profiles");
                },
              },
            ]}
          />
          <HeaderItems
            items={[
              {
                title: "Reset sample",
                icon: "arrow.counterclockwise",
                run: () => {
                  Alert.alert(
                    "Reset sample?",
                    "Discard your sample changes and bring back the failed deployment.",
                    [
                      { text: "Cancel", style: "cancel" },
                      { text: "Reset", style: "destructive", onPress: reset },
                    ],
                  );
                },
              },
            ]}
          />
        </>
      ) : (
        <ProfileMenu login={login} />
      )}
      <ProfileScreen content={Content} />
    </>
  );
}

/** Switch to another profile, or change this one. */
function ProfileMenu({ login }: { login: Profile }) {
  const leave = useLeaveProfile();
  const others = (useProfiles() ?? []).filter(({ id }) => id !== login.id);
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
                    leave(() => {
                      changeProfile(() => {
                        profiles.select(profile);
                        router.replace({
                          pathname: "/profiles/[profile]",
                          params: { profile: profile.id },
                        });
                      });
                    });
                  },
                })),
                {
                  title: "Add profile",
                  icon: "plus",
                  run: () => {
                    leave(() => {
                      router.push("/add-profile");
                    });
                  },
                },
                {
                  title: "All profiles",
                  icon: "list.bullet",
                  run: () => {
                    leave(() => {
                      router.dismissTo("/profiles");
                    });
                  },
                },
              ],
            },
            {
              group: [
                {
                  title: "Alerts",
                  icon: "bell",
                  run: () => {
                    openAlerts(login.id);
                  },
                },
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

/** How many replicas are healthy, and how much of that is known. */
function replicas(overview: Schemas["Overview"]) {
  const { healthy_replicas: healthy, desired_replicas: desired } = overview;
  const unknown = overview.missing_observations + overview.stale_observations;
  if (typeof healthy !== "number" || typeof desired !== "number" || desired === 0) return undefined;
  return (
    `${String(healthy)} of ${String(desired)} replicas healthy` +
    (unknown === 0 ? "" : `, ${String(unknown)} without a recent check`)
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
        <AlertsProblem />
        <Daemon profile={profile.id} rows={rows} />
      </>
    );
  return (
    <>
      <Fleet profile={profile} replicas={overview === undefined ? undefined : replicas(overview)} />
      {denied === undefined ? null : (
        <Section>
          <Row title="Problems and rollouts" detail={denied.message} {...failure(denied)} />
        </Section>
      )}
      <AlertsProblem />
      {overview === undefined ? null : <Findings profile={profile.id} overview={overview} />}
      {profile.origin === undefined ? (
        <Section title="About this sample">
          <Row
            title="How sign-in works"
            icon="person.crop.circle"
            detail="On your own installation, enter the dashboard address and approve the request in your browser with a passkey. This sample runs offline. Changes disappear when you leave."
          />
        </Section>
      ) : null}
      <Pinned profile={profile} />
      <Daemon profile={profile.id} rows={rows} />
    </>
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

function Pinned({ profile }: { profile: ViewProfile }) {
  const pins = profile.pins ?? [];
  if (pins.length === 0) return null;
  const environments = profile.applications.flatMap((app) =>
    app.environments.map((env) => ({ app, env })),
  );
  return (
    <Section title="Pinned">
      {pins.map((id) => {
        const found = environments.find(({ env }) => env.id === id);
        if (found === undefined)
          return (
            <Button
              key={id}
              title="Remove unavailable pin"
              onPress={() => {
                togglePin(profile, id);
              }}
            />
          );
        const status = running(found.env);
        return (
          <Row
            key={id}
            title={`${found.app.name} / ${found.env.name}`}
            value={status.label}
            tone={status.tone}
            {...deploymentLink(profile.id, found.app.id, id)}
          />
        );
      })}
    </Section>
  );
}

/** One line while the daemon is fine, and each check that isn’t. */
function Daemon({ profile, rows }: { profile: string; rows: Check[] }) {
  const { home, details } = summary(rows);
  return (
    <Section>
      <Row
        title="Daemon"
        icon="server.rack"
        {...home}
        hint="Shows dependency checks and resource use"
        onPress={() => {
          router.push({ pathname: "/profiles/[profile]/daemon", params: { profile } });
        }}
      />
      {details.map((row) => (
        <Row key={row.title} {...row} />
      ))}
    </Section>
  );
}

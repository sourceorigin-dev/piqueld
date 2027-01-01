import { router, Stack } from "expo-router";

import { ActivityLinks, Shown } from "@/browse.tsx";
import { useEnvironmentActions } from "@/controls.tsx";
import { RecentDeployments } from "@/deploymentList.tsx";
import { optionalText, running } from "@/deploymentStatus.ts";
import { EnvironmentScreen, type EnvironmentProps } from "@/environment.tsx";
import { HeaderItems, shareAction } from "@/header.tsx";
import { changeProfile, profiles, useOpenProfile } from "@/profileScreen.tsx";
import { openSite, Services, site, useRuntime } from "@/runtime.tsx";
import { since } from "@/time.ts";
import { Headline, Row, Section, Tiles } from "@/ui.tsx";

export default function Environment() {
  return <EnvironmentScreen content={Content} />;
}

/** The screens about one part of an environment. */
type Part = "logs" | "terminal" | "traffic" | "details";

function Content({ profile, application, environment }: EnvironmentProps) {
  const { login } = useOpenProfile();
  const { pending, actions } = useEnvironmentActions({ profile, application, environment });
  const runtime = useRuntime({ profile, environment });
  const url = runtime.data === undefined ? undefined : site(runtime.data);
  const status = running(environment);
  const health = optionalText(environment.status?.runtime_health);
  const last = environment.latest_operation;
  const preview = environment.kind?.type === "preview";
  const pinned = login?.pins?.includes(environment.id) === true;
  const params = {
    profile: profile.id,
    application: application.id,
    environment: environment.id,
  };
  const open = (part: Part, service?: string) => {
    router.push({
      pathname: `/profiles/[profile]/applications/[application]/[environment]/${part}`,
      params: { ...params, ...(service === undefined ? {} : { service }) },
    });
  };
  return (
    <>
      <Stack.Screen options={{ title: `${application.name} / ${environment.name}` }} />
      <HeaderItems
        items={[
          {
            title: "Environment actions",
            icon: pending ? "ellipsis.circle" : "ellipsis",
            items: [
              ...(pending ? [] : actions),
              {
                group: [
                  ...(login === undefined || preview
                    ? []
                    : [
                        {
                          title: pinned ? "Unpin from Home" : "Pin to Home",
                          icon: pinned ? ("pin.slash" as const) : ("pin" as const),
                          run: () => {
                            changeProfile(() => {
                              profiles.togglePin(login, environment.id);
                            });
                          },
                        },
                      ]),
                  ...[shareAction(profile, application.id, environment)].filter(
                    (action) => action !== null,
                  ),
                ],
              },
            ],
          },
        ]}
      />
      <Headline
        title={status.label}
        tone={status.tone}
        detail={[
          health,
          last === null || last === undefined ? null : `Last changed ${since(last.updated_at_ms)}`,
        ]
          .filter(Boolean)
          .join("\n")}
      />
      <Tiles
        tiles={[
          {
            title: "Logs",
            icon: "text.alignleft",
            onPress: () => {
              open("logs");
            },
          },
          {
            title: "Terminal",
            icon: "apple.terminal",
            onPress: () => {
              open("terminal");
            },
          },
          {
            title: "Traffic",
            icon: "chart.bar",
            onPress: () => {
              open("traffic");
            },
          },
          {
            title: "Open site",
            icon: "safari",
            hint: url ?? "No address is ready",
            onPress:
              url === undefined || profile.origin === undefined
                ? undefined
                : () => {
                    openSite(url);
                  },
          },
        ]}
      />
      <Shown reply={runtime} label="services">
        {(snapshot) => (
          <Services
            snapshot={snapshot}
            live={profile.origin !== undefined}
            openLogs={(service) => {
              open("logs", service);
            }}
          />
        )}
      </Shown>
      <RecentDeployments profile={profile} application={application} environment={environment} />
      <Section>
        <ActivityLinks id={profile.id} environment={environment} />
        <Row
          title="Release, volumes and links"
          icon="externaldrive"
          onPress={() => {
            open("details");
          }}
        />
        {preview ? null : (
          <Row
            title="Generated secrets"
            icon="key"
            onPress={() => {
              router.push({ pathname: "/profiles/[profile]/secrets", params });
            }}
          />
        )}
      </Section>
    </>
  );
}

import { Stack } from "expo-router";

import { Shown } from "@/browse.tsx";
import { RecentDeployments } from "@/deploymentList.tsx";
import { optionalText, running } from "@/deploymentStatus.ts";
import { EnvironmentScreen, type EnvironmentProps } from "@/environment.tsx";
import { HeaderItems, shareAction } from "@/header.tsx";
import { openSite, Services, site, useRuntime } from "@/runtime.tsx";
import { since } from "@/time.ts";
import { Headline, Tiles } from "@/ui.tsx";

export default function Environment() {
  return <EnvironmentScreen content={Content} />;
}

function Content({ profile, application, environment }: EnvironmentProps) {
  const runtime = useRuntime({ profile, environment });
  const url = runtime.data === undefined ? undefined : site(runtime.data);
  const status = running(environment);
  const health = optionalText(environment.status?.runtime_health);
  const last = environment.latest_operation;
  return (
    <>
      <Stack.Screen options={{ title: `${application.name} / ${environment.name}` }} />
      <HeaderItems
        items={[
          {
            title: "Environment actions",
            icon: "ellipsis",
            items: [shareAction(profile, application.id, environment)],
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
        {(snapshot) => <Services snapshot={snapshot} live={profile.origin !== undefined} />}
      </Shown>
      <RecentDeployments profile={profile} application={application} environment={environment} />
    </>
  );
}

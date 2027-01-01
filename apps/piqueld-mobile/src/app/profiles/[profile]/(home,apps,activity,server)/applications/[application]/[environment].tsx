import { Stack } from "expo-router";

import { RecentDeployments } from "@/deploymentList.tsx";
import { optionalText, running } from "@/deploymentStatus.ts";
import { EnvironmentScreen, type EnvironmentProps } from "@/environment.tsx";
import { HeaderItems, shareAction } from "@/header.tsx";
import { since } from "@/time.ts";
import { Headline } from "@/ui.tsx";

export default function Environment() {
  return <EnvironmentScreen content={Content} />;
}

function Content({ profile, application, environment }: EnvironmentProps) {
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
      <RecentDeployments profile={profile} application={application} environment={environment} />
    </>
  );
}

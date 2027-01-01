import { Stack, useLocalSearchParams } from "expo-router";

import { deploymentLink, Shown, Unavailable } from "@/browse.tsx";
import { revisionName, useDeployment } from "@/deploymentList.tsx";
import { failureSummary, outcome, stepName } from "@/deploymentStatus.ts";
import { EnvironmentScreen, type EnvironmentProps } from "@/environment.tsx";
import { HeaderItems, shareAction } from "@/header.tsx";
import { dateTime } from "@/time.ts";
import { Headline, Row, Section } from "@/ui.tsx";

export default function Deployment() {
  return <EnvironmentScreen content={Content} />;
}

function Content(props: EnvironmentProps) {
  const { profile, application, environment } = props;
  const { deployment: id } = useLocalSearchParams<{ deployment: string }>();
  const reply = useDeployment(props, id);
  return (
    <>
      <Stack.Screen options={{ title: `${application.name} / ${environment.name}` }} />
      <HeaderItems
        items={[
          {
            title: "Deployment actions",
            icon: "ellipsis",
            items: [
              {
                title: "Open environment",
                icon: "square.stack.3d.up",
                run: deploymentLink(profile.id, application.id, environment.id).onPress,
              },
              shareAction(profile, application.id, environment, id),
            ],
          },
        ]}
      />
      <Shown reply={reply} label="deployment">
        {(detail) => {
          if (detail === undefined) return <Unavailable />;
          const { operation, steps } = detail;
          const result = outcome(operation.state);
          return (
            <>
              <Headline
                title={result.label}
                tone={result.tone}
                detail={
                  operation.state === "failed"
                    ? failureSummary(operation)
                    : `${revisionName(detail)}\n${dateTime(operation.created_at_ms)}`
                }
              />
              <Section title="Steps">
                {steps === undefined ? (
                  <Row title="Step history unavailable" />
                ) : steps.length === 0 ? (
                  <Row title="No steps yet" />
                ) : (
                  steps.map(({ phase, resource, state }, index) => {
                    const { label, tone } = outcome(state);
                    return (
                      <Row
                        key={index}
                        title={stepName(phase)}
                        {...(typeof resource === "string" ? { detail: resource } : {})}
                        value={label}
                        tone={tone}
                      />
                    );
                  })
                )}
              </Section>
            </>
          );
        }}
      </Shown>
    </>
  );
}

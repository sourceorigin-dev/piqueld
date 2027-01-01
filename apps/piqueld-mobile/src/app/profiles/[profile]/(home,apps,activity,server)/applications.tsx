import { router } from "expo-router";

import { deploymentLink } from "@/browse.tsx";
import { running } from "@/deploymentStatus.ts";
import { ProfileScreen, type ViewProfile } from "@/profileScreen.tsx";
import { Empty, Row, Section } from "@/ui.tsx";

export default function Applications() {
  return <ProfileScreen content={Content} />;
}

function Content({ profile }: { profile: ViewProfile }) {
  const shown = [...profile.applications].sort((a, b) => a.name.localeCompare(b.name));
  if (shown.length === 0)
    return (
      <Empty
        icon="shippingbox"
        title="No applications yet"
        detail="Applications you can read appear here."
      />
    );
  return (
    <>
      {shown.map((application) => (
        <Section key={application.id}>
          <Row
            strong
            title={application.name}
            {...(application.delete_intent
              ? { value: "Deleting", tone: "pending" }
              : application.environments.length === 0
                ? { value: "No environments" }
                : {})}
            hint="Shows this application’s environments, releases and settings"
            onPress={() => {
              router.push({
                pathname: "/profiles/[profile]/applications/[application]",
                params: { profile: profile.id, application: application.id },
              });
            }}
          />
          {application.environments.map((env) => {
            const status = running(env);
            return (
              <Row
                key={env.id}
                title={env.name}
                value={status.label}
                tone={status.tone}
                {...deploymentLink(profile.id, application.id, env.id)}
              />
            );
          })}
        </Section>
      ))}
    </>
  );
}

import { Dashboard, deploymentLink, Unavailable, useSelection } from "../../../../browse.tsx";
import { running } from "../../../../deploymentStatus.ts";
import { ProfileScreen, type ViewProfile } from "../../../../profileScreen.tsx";
import { Row, Section } from "../../../../ui.tsx";

export default function Application() {
  return <ProfileScreen content={Content} />;
}

function Content({ profile }: { profile: ViewProfile }) {
  const { application } = useSelection(profile);
  if (application === undefined) return <Unavailable />;
  return (
    <>
      <Section title={application.name}>
        {application.environments.length === 0 ? <Row title="No environments yet" /> : null}
        {application.environments.map((environment) => {
          const status = running(environment);
          return (
            <Row
              key={environment.id}
              title={environment.name}
              value={status.label}
              tone={status.tone}
              {...(environment.kind?.type === "preview" ? { detail: "Preview" } : {})}
              {...deploymentLink(profile.id, application.id, environment.id)}
            />
          );
        })}
      </Section>
      <Dashboard profile={profile} application={application.id} />
    </>
  );
}

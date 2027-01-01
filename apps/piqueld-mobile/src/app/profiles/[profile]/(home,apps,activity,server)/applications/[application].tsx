import { router, Stack } from "expo-router";

import { deploymentLink, Unavailable, useSelection } from "@/browse.tsx";
import { permitted, type Target } from "@/commands.ts";
import { running } from "@/deploymentStatus.ts";
import { HeaderItems, shareAction } from "@/header.tsx";
import { ProfileScreen, type ViewProfile } from "@/profileScreen.tsx";
import { since } from "@/time.ts";
import { Empty, Row, Section, type IconName } from "@/ui.tsx";

export default function Application() {
  return <ProfileScreen content={Content} />;
}

/** Where an environment’s deployments come from. */
function source({ source }: Target["environment"], application: Target["application"]) {
  switch (source.type) {
    case "saved":
      return "Saved manifest";
    case "branch":
      return source.branch;
    case "promoted":
      return `Promoted from ${application.environments.find((env) => env.id === source.environment)?.name ?? "another environment"}`;
  }
}

function Content({ profile }: { profile: ViewProfile }) {
  const { application } = useSelection(profile);
  if (application === undefined) return <Unavailable />;
  const params = { profile: profile.id, application: application.id };
  const link = (
    title: string,
    icon: IconName,
    pathname:
      | "/profiles/[profile]/applications/[application]/previews"
      | "/profiles/[profile]/applications/[application]/releases"
      | "/profiles/[profile]/applications/[application]/manifest"
      | "/profiles/[profile]/secrets"
      | "/profiles/[profile]/manage",
  ) => ({
    title,
    icon,
    onPress: () => {
      router.push({ pathname, params });
    },
  });
  const editable =
    !application.delete_intent &&
    (profile.origin === undefined || permitted(profile, application.id, "apps:write"));
  return (
    <>
      <Stack.Screen options={{ title: application.name }} />
      <HeaderItems
        items={[
          {
            title: "Application actions",
            icon: "ellipsis",
            items: [
              editable
                ? {
                    title: "Edit manifest",
                    icon: "square.and.pencil",
                    run: () => {
                      router.push({ pathname: "/profiles/[profile]/editor", params });
                    },
                  }
                : null,
              shareAction(profile, application.id),
            ],
          },
        ]}
      />
      {application.environments.length === 0 ? (
        <Empty
          icon="square.stack.3d.up"
          title="No environments yet"
          detail="Add one under Settings to deploy this application."
        />
      ) : (
        <Section title="Environments">
          {application.environments.map((environment) => {
            const status = running(environment);
            const last = environment.latest_operation?.updated_at_ms;
            return (
              <Row
                key={environment.id}
                title={environment.name}
                value={status.label}
                tone={status.tone}
                detail={
                  source(environment, application) +
                  (typeof last === "number" ? `, changed ${since(last)}` : "")
                }
                {...deploymentLink(profile.id, application.id, environment.id)}
              />
            );
          })}
        </Section>
      )}
      <Section>
        <Row
          {...link(
            "Previews",
            "arrow.triangle.branch",
            "/profiles/[profile]/applications/[application]/previews",
          )}
        />
        <Row
          {...link(
            "Releases",
            "shippingbox",
            "/profiles/[profile]/applications/[application]/releases",
          )}
        />
      </Section>
      <Section>
        <Row
          {...link(
            "Manifest",
            "doc.text",
            "/profiles/[profile]/applications/[application]/manifest",
          )}
          value={`Revision ${String(application.generation)}`}
        />
        <Row {...link("Secrets", "key", "/profiles/[profile]/secrets")} />
        <Row {...link("Settings", "gearshape", "/profiles/[profile]/manage")} />
      </Section>
    </>
  );
}

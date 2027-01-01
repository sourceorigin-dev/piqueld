import { router, Stack, useLocalSearchParams } from "expo-router";
import { useState } from "react";
import { Pressable } from "react-native";
import { Controls } from "../../../../../controls.tsx";
import { Traffic } from "../../../../../traffic.tsx";
import { Logs } from "../../../../../logs.tsx";
import { Menu } from "../../../../../filters.tsx";
import { Terminal } from "../../../../../terminal.tsx";
import { Runtime } from "../../../../../runtime.tsx";
import {
  ActivityLink,
  PageActions,
  deploymentLink,
  Read,
  Unavailable,
  useSelection,
} from "../../../../../browse.tsx";
import { usePages } from "../../../../../history.tsx";
import { history, deploymentLimit, type DeploymentPage } from "../../../../../deployments.ts";
import { optionalText, outcome, running } from "../../../../../deploymentStatus.ts";
import {
  ProfileScreen,
  profiles,
  changeProfile,
  type ViewProfile,
} from "../../../../../profileScreen.tsx";
import { sampleDeployments } from "../../../../../sample.ts";
import { Headline, Icon, Loading, Row, Section } from "../../../../../ui.tsx";

const tabs = ["Deployments", "Runtime", "Logs", "Traffic", "Terminal"] as const;

export default function Environment() {
  return <ProfileScreen content={Content} />;
}

function Content({ profile }: { profile: ViewProfile }) {
  const { view } = useLocalSearchParams<{ view?: string }>();
  const [tab, setTab] = useState<(typeof tabs)[number]>(view === "logs" ? "Logs" : "Deployments");
  const [service, setService] = useState<string>();
  const pages = usePages<string>("deployments", profile);
  const { application, environment, pending } = useSelection(profile);
  if (pending) return <Loading label="preview" />;
  if (application === undefined || environment === undefined) return <Unavailable />;
  const status = running(environment);
  const pinned = profile.origin !== undefined && profile.pins?.includes(environment.id) === true;
  const health = optionalText(environment.status?.runtime_health);
  return (
    <>
      <Stack.Screen
        options={{
          title: application.name,
          headerRight: () =>
            profile.origin === undefined || environment.kind?.type === "preview" ? null : (
              <Pressable
                style={{ height: 44, width: 44, alignItems: "center", justifyContent: "center" }}
                accessibilityRole="button"
                accessibilityLabel={pinned ? "Unpin from overview" : "Pin to overview"}
                onPress={() => {
                  changeProfile(() => {
                    profiles.togglePin(profile, environment.id);
                  });
                }}
              >
                <Icon name={pinned ? "pin.fill" : "pin"} />
              </Pressable>
            ),
        }}
      />
      <Headline
        title={environment.name}
        tone={status.tone}
        detail={[status.label, health].filter(Boolean).join(" • ")}
      />
      <Menu label="View" choices={tabs} value={tab} onChange={setTab} />
      {tab === "Terminal" ? (
        <Terminal profile={profile} application={application} environment={environment} />
      ) : tab === "Traffic" ? (
        <Traffic profile={profile} environment={environment} />
      ) : tab === "Logs" ? (
        <Logs profile={profile} environment={environment} service={service} onSelect={setService} />
      ) : tab === "Runtime" ? (
        <Runtime
          profile={profile}
          environment={environment}
          openLogs={(name) => {
            setService(name);
            setTab("Logs");
          }}
        />
      ) : (
        <>
          <Controls profile={profile} application={application} environment={environment} />
          {pages.newer}
          <Read<DeploymentPage>
            profile={profile}
            label="deployments"
            resource={`deployments/${environment.id}/${pages.cursor ?? ""}`}
            load={(client, signal) => history(client, signal, environment.id, pages.cursor)}
            sample={() => {
              const all = sampleDeployments(environment);
              const start = Number(pages.cursor ?? 0);
              const end = start + deploymentLimit;
              return {
                items: all.slice(start, end),
                next_cursor: end < all.length ? String(end) : null,
              };
            }}
          >
            {({ items: deployments, next_cursor }) => (
              <>
                <Section
                  title={pages.cursor === undefined ? "Recent deployments" : "Earlier deployments"}
                >
                  {deployments.length === 0 ? <Row title="No deployments yet" /> : null}
                  {deployments.map(({ operation, git_sha, current_target }) => {
                    const result = outcome(operation.state);
                    const revision = typeof git_sha === "string" ? ` · ${git_sha.slice(0, 8)}` : "";
                    return (
                      <Row
                        key={operation.id}
                        title={`Revision ${String(operation.generation)}${revision}`}
                        detail={
                          new Date(operation.created_at_ms).toLocaleString() +
                          (current_target ? "\nCurrent target" : "")
                        }
                        value={result.label}
                        tone={result.tone}
                        {...deploymentLink(
                          profile.id,
                          application.id,
                          environment.id,
                          operation.id,
                        )}
                      />
                    );
                  })}
                </Section>
                {pages.older(next_cursor)}
              </>
            )}
          </Read>
        </>
      )}
      <Section>
        {environment.kind?.type !== "preview" ? (
          <Row
            title="Generated secrets"
            icon="key"
            onPress={() => {
              router.push({
                pathname: "/profiles/[profile]/secrets",
                params: {
                  profile: profile.id,
                  application: application.id,
                  environment: environment.id,
                },
              });
            }}
          />
        ) : null}
        <ActivityLink id={profile.id} environment={environment} />
      </Section>
      <PageActions profile={profile} application={application.id} environment={environment} />
    </>
  );
}
